use crate::{Draft, Error, Result};
use serde_json::Value;

pub fn parse(raw: &str) -> Result<(String, Draft)> {
    let root: Value = serde_json::from_str(raw.trim_start_matches('\u{feff}'))
        .map_err(|_| Error::Invalid("无法解析 .sy 文件，请检查文件是否损坏或加密"))?;
    let id = root["ID"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or(Error::Invalid("缺少文档 ID"))?;
    if root["Type"] != "NodeDocument"
        || !matches!(root["Spec"].as_str(), Some("2" | "3" | "5"))
        || !root["Children"].is_array()
    {
        return Err(Error::Invalid("仅支持未加密的思源 Spec 2、3、5 文档"));
    }
    let mut body = String::new();
    render(&root, &mut body);
    Ok((
        id.into(),
        Draft {
            title: root["Properties"]["title"].as_str().unwrap_or(id).into(),
            body: body.trim_end().into(),
        },
    ))
}

fn render(node: &Value, out: &mut String) {
    let kind = node["Type"].as_str().unwrap_or("");
    match kind {
        "NodeHeading" => {
            let level = node["HeadingLevel"].as_u64().unwrap_or(1).clamp(1, 6);
            out.push_str(&"#".repeat(level as usize));
            out.push(' ');
        }
        "NodeListItem" => out.push_str("- "),
        "NodeBlockquote" => out.push_str("> "),
        "NodeCodeBlock" => out.push_str("\n```\n"),
        "NodeSoftBreak" | "NodeHardBreak" => out.push('\n'),
        "NodeThematicBreak" => out.push_str("\n---\n"),
        "NodeTextMark" => out.push_str(
            node["TextMarkTextContent"]
                .as_str()
                .or(node["TextMarkInlineMathContent"].as_str())
                .unwrap_or(""),
        ),
        "NodeCodeBlockFenceOpenMarker"
        | "NodeCodeBlockFenceCloseMarker"
        | "NodeCodeBlockFenceInfoMarker" => return,
        _ => {
            if let Some(text) = node["Data"].as_str() {
                out.push_str(text)
            }
        }
    }
    if let Some(nodes) = node["Children"].as_array() {
        for child in nodes {
            render(child, out)
        }
    }
    match kind {
        "NodeCodeBlock" => out.push_str("\n```\n\n"),
        "NodeParagraph" | "NodeHeading" | "NodeTable" | "NodeCallout" => out.push_str("\n\n"),
        "NodeTableCell" => out.push('\t'),
        "NodeTableRow" => out.push('\n'),
        _ => (),
    }
}
