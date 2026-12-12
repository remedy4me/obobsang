//! Slash commands operate on one ordinary live row. A structural insertion
//! precedes the anchor row, so neither its ID nor its children are consumed.
use crate::{Error, Result, block_dom, blocks, paragraph};
use base64::{Engine, engine::general_purpose::STANDARD};
use rusqlite::Connection;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashSet;

#[derive(Debug, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Command {
    Heading { level: u8 },
    Code { language: String, source: String },
    Math { source: String },
    Divider {},
}

const BAD: Error = Error::Invalid("请在未折叠、无特殊标记的段落或标题中使用斜线命令");
const CODE: Error =
    Error::Invalid("代码不能为空、含无效控制字符或超过 256 KiB，语言需为普通代码语言");

fn heading(block: &mut Value, level: u8) -> Result<()> {
    let old = block["HeadingLevel"].as_u64().unwrap_or(0);
    if level > 6
        || old == level as u64
        || block["Type"] == "NodeParagraph" && block.get("HeadingLevel").is_some()
        || block
            .as_object()
            .ok_or(BAD)?
            .keys()
            .any(|k| k.starts_with("Heading") && k != "HeadingLevel")
    {
        return Err(BAD);
    }
    if block["Children"][0]["Type"] == "NodeHeadingC8hMarker" {
        let children = block["Children"].as_array_mut().ok_or(BAD)?;
        let marker = &children[0];
        if marker
            .as_object()
            .ok_or(BAD)?
            .keys()
            .any(|k| k != "Type" && k != "Data")
            || marker["Data"] != format!("{} ", "#".repeat(old as usize))
            || children
                .get(1)
                .is_some_and(|n| n["Type"] == "NodeKramdownSpanIAL")
        {
            return Err(BAD);
        }
        if level == 0 {
            children.remove(0);
        } else {
            children[0]["Data"] = json!(format!("{} ", "#".repeat(level.into())));
        }
    }
    blocks::level(block, level)
}
fn code(language: String, source: String) -> Result<Value> {
    if language.len() > 40
        || source.len() > 256 * 1024
        || source.trim().is_empty()
        || source
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\t' | '\r'))
    {
        return Err(CODE);
    }
    let source = source.replace("\r\n", "\n").replace('\r', "\n");
    let size = (source
        .split(|c| c != '`')
        .map(str::len)
        .max()
        .unwrap_or_default()
        + 1)
    .max(3);
    if size > 4096 {
        return Err(CODE);
    }
    let fence = "`".repeat(size);
    Ok(
        json!({"Type":"NodeCodeBlock","IsFencedCodeBlock":true,"Children":[
            {"Type":"NodeCodeBlockFenceOpenMarker","Data":fence},
            {"Type":"NodeCodeBlockFenceInfoMarker","CodeBlockInfo":STANDARD.encode(language)},
            {"Type":"NodeCodeBlockCode","Data":source},
            {"Type":"NodeCodeBlockFenceCloseMarker","Data":fence}
        ]}),
    )
}

impl Command {
    pub(crate) fn apply(
        self,
        db: &Connection,
        root: &mut Value,
        path: &[usize],
        now: &str,
    ) -> Result<Option<String>> {
        let (&at, parent) = path.split_last().ok_or(BAD)?;
        let anchor = &paragraph::siblings(root, parent, at, at)?[at];
        if anchor["Properties"]["heading-fold"] == "1" {
            return Err(BAD);
        }
        let mut node = match self {
            Self::Heading { level } => {
                heading(paragraph::touch_path(root, path, now)?, level)?;
                return Ok(None);
            }
            Self::Code { language, source } => code(language, source)?,
            Self::Math { source } => json!({"Type":"NodeMathBlock","Children":[
                {"Type":"NodeMathBlockOpenMarker"},
                {"Type":"NodeMathBlockContent","Data":crate::math_edit::formula(&source,false)?},
                {"Type":"NodeMathBlockCloseMarker"}
            ]}),
            Self::Divider {} => json!({"Type":"NodeThematicBreak"}),
        };
        let id = blocks::new_id(db, now)?;
        if paragraph::occurrences(root, &HashSet::from([id.as_str()])) != 0 {
            return Err(BAD);
        }
        node["ID"] = json!(id);
        node["Properties"] = json!({"id":id,"updated":now});
        block_dom::write::fresh(db, std::slice::from_mut(&mut node), now)?;
        // Includes the language allowlist and the non-executable code fence
        // checks used for native editor interchange.
        block_dom::render(&node)?;
        let scope = paragraph::touch_path(root, parent, now)?;
        if scope["Type"] == "NodeList" {
            return Err(BAD);
        }
        scope["Children"]
            .as_array_mut()
            .ok_or(BAD)?
            .insert(at, node);
        Ok(Some(id))
    }
}
