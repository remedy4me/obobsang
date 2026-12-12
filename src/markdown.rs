use crate::{Result, Store};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::Value;

impl Store {
    /// Export the current version, without replacing the plain search index or
    /// materializing a block tree for notes that still contain Markdown source.
    pub fn markdown(&self, id: i64) -> Result<String> {
        let note = self.get(id)?;
        let body = if note.structured {
            render(&self.document(id, note.revision)?)
        } else {
            note.body
        };
        Ok(format!("# {}\n\n{body}", note.title))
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
            '\\' | '[' | ']' | '*' | '_' | '`' | '~' => {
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
    let prefix = url.split(['/', '?', '#']).next().unwrap_or_default();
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

fn mark(node: &Value) -> String {
    let text = node["TextMarkTextContent"].as_str().unwrap_or_default();
    let types = node["TextMarkType"].as_str().unwrap_or_default();
    let has = |name: &str| types.split_whitespace().any(|t| t == name);
    let mut value = if has("code") {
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
    } else if has("inline-math") {
        format!(
            "${}$",
            node["TextMarkInlineMathContent"].as_str().unwrap_or(text)
        )
    } else if has("tag") {
        format!("#{}#", escape(text))
    } else {
        escape(text)
    };
    if let Some(id) = node["TextMarkBlockRefID"].as_str() {
        if value.is_empty() {
            value = escape(id)
        }
        value = link(&value, &format!("siyuan://blocks/{id}"), "", false);
    } else if let Some(dest) = node["TextMarkAHref"].as_str() {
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
            let cells: Vec<_> = children(row)
                .iter()
                .map(|cell| join(cell, "").replace('|', "\\|").replace('\n', "<br>"))
                .collect();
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
        "NodeTextMark" => mark(node),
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
