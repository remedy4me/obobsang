//! The reader predicts a small subset of block commands so typing can
//! continue during a save. Verify its prediction before committing, never
//! accept a replacement tree or HTML from the WebView.
use crate::{Error, Result, Store, blocks::Edit, paragraph, siyuan};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

type Scope = (String, Option<String>, Option<u64>);

#[derive(Debug, Deserialize)]
pub struct Line {
    path: Vec<usize>,
    id: Option<String>,
    level: Option<u8>,
    scope: Option<Vec<Scope>>,
    parts: Vec<(String, Option<String>, Option<String>)>,
    source: Option<crate::source_block::Source>,
}

#[derive(Debug, Serialize)]
pub struct Saved {
    pub revision: i64,
    pub body: String,
    pub ids: Vec<Option<String>>,
    pub parents: Vec<Vec<String>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub inserted: Vec<String>,
}

fn mismatch() -> Error {
    Error::Invalid("原位编辑与文档结构不一致，已取消本次保存")
}

fn paragraph_at<'a>(root: &'a Value, path: &[usize]) -> Result<&'a Value> {
    if path.is_empty() || path.len() > 63 || root["Type"] != "NodeDocument" {
        return Err(mismatch());
    }
    let mut node = root;
    for &i in path {
        if !matches!(
            node["Type"].as_str(),
            Some(
                "NodeDocument"
                    | "NodeList"
                    | "NodeListItem"
                    | "NodeBlockquote"
                    | "NodeSuperBlock"
                    | "NodeCallout"
            )
        ) {
            return Err(mismatch());
        }
        node = node["Children"].get(i).ok_or_else(mismatch)?;
        if node["Properties"]["fold"] == "1" {
            return Err(mismatch());
        }
    }
    if !matches!(node["Type"].as_str(), Some("NodeParagraph" | "NodeHeading")) {
        return Err(mismatch());
    }
    Ok(node)
}

fn scope_ids(root: &Value, line: &Line) -> Result<Vec<String>> {
    let Some(expected) = line.scope.as_ref() else {
        return Ok(Vec::new());
    };
    if line.path.len() != expected.len() + 1 {
        return Err(mismatch());
    }
    let mut current = root;
    let mut result = Vec::new();
    for (&at, (kind, id, list_type)) in line.path.iter().zip(expected) {
        current = current["Children"].get(at).ok_or_else(mismatch)?;
        let actual = current["ID"].as_str().ok_or_else(mismatch)?;
        if current["Type"] != *kind
            || id.as_ref().is_some_and(|v| v != actual)
            || list_type.is_some_and(|t| t != current["ListData"]["Typ"].as_u64().unwrap_or(0))
        {
            return Err(mismatch());
        }
        result.push(actual.to_owned());
    }
    Ok(result)
}
fn visible(node: &Value) -> Result<String> {
    let text = match node["Type"].as_str() {
        Some("NodeText") => node["Data"].as_str().unwrap_or_default().to_string(),
        Some("NodeTextMark") => {
            siyuan::decode_entities(node["TextMarkTextContent"].as_str().unwrap_or_default())
        }
        _ => return Err(mismatch()),
    };
    Ok(text.replace("\r\n", "\n"))
}

fn verify(root: &Value, line: &Line) -> Result<Option<String>> {
    if let Some(source) = &line.source {
        if !line.parts.is_empty() || line.level.is_some() {
            return Err(mismatch());
        }
        return Ok(Some(source.verify(root, &line.path, line.id.as_deref())?));
    }
    let block = paragraph_at(root, &line.path)?;
    let id = block["ID"].as_str();
    let actual = if block["Type"] == "NodeHeading" {
        block["HeadingLevel"].as_u64()
    } else {
        Some(0)
    };
    if line.level.is_some_and(|level| Some(level as u64) != actual) {
        return Err(mismatch());
    }
    if line
        .id
        .as_deref()
        .is_some_and(|expected| Some(expected) != id)
    {
        return Err(mismatch());
    }
    let children = block["Children"]
        .as_array()
        .map_or(&[][..], |v| v.as_slice());
    if children.len() != line.parts.len() {
        return Err(mismatch());
    }
    for (node, (kind, style, text)) in children.iter().zip(&line.parts) {
        if node["Type"] != *kind || node["TextMarkType"].as_str() != style.as_deref() {
            return Err(mismatch());
        }
        // References, formulas and other opaque nodes have no writable text
        // in this editor. Their visible labels may be resolved dynamically.
        if let Some(expected) = text
            && visible(node)? != *expected
        {
            return Err(mismatch());
        }
    }
    Ok(id.map(str::to_owned))
}

// A caret beside a protected reference needs a real text node. Insert
// between complete inline units, never between a span and its attributes.
pub(crate) fn insert(
    root: &mut Value,
    parent: &[usize],
    index: usize,
    text: String,
    now: &str,
) -> Result<()> {
    let block = paragraph_at(root, parent)?;
    let nodes = block["Children"].as_array().ok_or_else(mismatch)?;
    if text.contains('\0')
        || index > nodes.len()
        || nodes.get(index).is_some_and(|n| {
            matches!(
                n["Type"].as_str(),
                Some("NodeKramdownSpanIAL" | "NodeHeadingC8hMarker")
            )
        })
    {
        return Err(mismatch());
    }
    let target = paragraph::touch_path(root, parent, now)?;
    target["Children"]
        .as_array_mut()
        .ok_or_else(mismatch)?
        .insert(index, json!({"Type":"NodeText","Data":text}));
    Ok(())
}

pub(crate) fn check(root: &Value, edit: &Edit) -> Result<()> {
    match edit {
        Edit::Text { path, .. } => {
            let (index, parent) = path.split_last().ok_or_else(mismatch)?;
            if let Ok(block) = paragraph_at(root, path) {
                if block.get("Data").is_some_and(|v| v != "") {
                    return Err(mismatch());
                }
                return Ok(());
            }
            let block = paragraph_at(root, parent)?;
            let leaf = block["Children"].get(*index).ok_or_else(mismatch)?;
            if !crate::format::editable(leaf) {
                return Err(mismatch());
            }
        }
        Edit::FormatRange { parent, .. } => {
            paragraph_at(root, parent)?;
        }
        Edit::InlineObject { patch } => {
            paragraph_at(root, &patch.parent)?;
        }
        Edit::Outline { path, .. } | Edit::Slash { path, .. } => {
            paragraph_at(root, path)?;
        }
        Edit::PasteRich { insertion } => {
            paragraph_at(root, &insertion.path)?;
        }
        Edit::SourceBlock { .. }
        | Edit::InsertInline { .. }
        | Edit::SplitBlock { .. }
        | Edit::SplitNested { .. }
        | Edit::JoinPrevious { .. }
        | Edit::JoinNested { .. } => (),
        _ => return Err(mismatch()),
    }
    Ok(())
}

impl Store {
    pub fn edit_live(
        &self,
        id: i64,
        revision: i64,
        edits: Vec<Edit>,
        lines: Vec<Line>,
    ) -> Result<Saved> {
        if lines.is_empty() || lines.len() > 4096 {
            return Err(mismatch());
        }
        let (revision, (ids, body, parents), inserted) =
            self.edit_with(id, revision, edits, true, |root, body| {
                let ids = lines
                    .iter()
                    .map(|line| verify(root, line))
                    .collect::<Result<Vec<_>>>()?;
                let parents = lines
                    .iter()
                    .map(|line| scope_ids(root, line))
                    .collect::<Result<_>>()?;
                Ok((ids, body.to_owned(), parents))
            })?;
        Ok(Saved {
            revision,
            body,
            ids,
            parents,
            inserted,
        })
    }
}
