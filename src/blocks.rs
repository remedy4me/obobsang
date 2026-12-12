use crate::{Draft, Error, Result, Store, check, siyuan};
use rusqlite::{Connection, params};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Edit {
    Format {
        path: Vec<usize>,
        start: usize,
        end: usize,
        style: String,
    },
    Bookmark {
        index: Option<usize>,
        label: String,
    },
    Tag {
        index: usize,
        label: String,
    },
    Text {
        path: Vec<usize>,
        text: String,
    },
    Insert {
        index: usize,
        text: String,
        level: u8,
    },
    Move {
        index: usize,
        to: usize,
    },
    Delete {
        index: usize,
    },
    Heading {
        index: usize,
        level: u8,
    },
    Reference {
        index: usize,
        target: String,
        label: String,
    },
}
fn invalid() -> Error {
    Error::Invalid("块路径无效或不支持此操作")
}
pub(crate) fn stamp(db: &Connection) -> Result<String> {
    Ok(db.query_row(
        "SELECT strftime('%Y%m%d%H%M%S','now','localtime')",
        [],
        |r| r.get(0),
    )?)
}
pub(crate) fn new_id(db: &Connection, now: &str) -> Result<String> {
    let suffix: String = db.query_row("SELECT lower(substr(hex(randomblob(5)),1,7))", [], |r| {
        r.get(0)
    })?;
    Ok(format!("{now}-{suffix}"))
}
fn level(block: &mut Value, n: u8) -> Result<()> {
    if n > 6
        || !matches!(
            block["Type"].as_str(),
            Some("NodeParagraph" | "NodeHeading")
        )
    {
        return Err(invalid());
    }
    if n == 0 {
        block["Type"] = json!("NodeParagraph");
        block.as_object_mut().unwrap().remove("HeadingLevel");
    } else {
        block["Type"] = json!("NodeHeading");
        block["HeadingLevel"] = json!(n);
    }
    Ok(())
}
pub(crate) fn paragraph(db: &Connection, now: &str, text: &str) -> Result<Value> {
    let id = new_id(db, now)?;
    Ok(
        json!({"ID":id,"Type":"NodeParagraph","Properties":{"id":id,"updated":now},
   "Children":[{"Type":"NodeText","Data":text}]}),
    )
}
pub(crate) fn touch(node: &mut Value, now: &str) -> Result<()> {
    if node.get("ID").is_some() {
        if !node["Properties"].is_null() && !node["Properties"].is_object() {
            return Err(invalid());
        }
        node["Properties"]["updated"] = json!(now);
    }
    Ok(())
}

fn edit_text(root: &mut Value, path: &[usize], text: &str, now: &str) -> Result<()> {
    if path.is_empty() || path.len() > 64 || text.contains('\0') {
        return Err(invalid());
    }
    let mut node = root;
    for &index in path {
        node = node
            .get_mut("Children")
            .and_then(|c| c.get_mut(index))
            .ok_or_else(invalid)?;
        touch(node, now)?;
    }
    match node["Type"].as_str() {
        Some("NodeText" | "NodeCodeBlockCode" | "NodeCodeSpanContent" | "NodeMathBlockContent") => {
            node["Data"] = json!(text)
        }
        Some("NodeTextMark") if node["TextMarkTextContent"].is_string() => {
            node["TextMarkTextContent"] = json!(text)
        }
        Some("NodeParagraph" | "NodeHeading")
            if node["Children"].is_null()
                || node["Children"].as_array().is_some_and(Vec::is_empty) =>
        {
            node["Children"] = json!([{"Type":"NodeText","Data":text}])
        }
        _ => return Err(invalid()),
    }
    Ok(())
}

impl Store {
    pub fn document(&self, id: i64, revision: i64) -> Result<Value> {
        let (structure, source_id, title, body, current): (
            Option<String>,
            Option<String>,
            String,
            String,
            i64,
        ) = self.0.query_row(
            "SELECT structure,source_id,title,body,revision FROM notes WHERE id=?",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )?;
        if current != revision {
            return Err(Error::Conflict);
        }
        let initialize = structure.is_none();
        let mut root = if let Some(raw) = structure {
            serde_json::from_str::<Value>(raw.trim_start_matches('\u{feff}'))
                .map_err(|_| invalid())?
        } else {
            let now = stamp(&self.0)?;
            let doc_id = match source_id {
                Some(v) => v,
                None => new_id(&self.0, &now)?,
            };
            let mut blocks = Vec::new();
            for part in body.split("\n\n") {
                if blocks.len() >= 50000 {
                    return Err(Error::Invalid("段落过多，请拆分文档"));
                }
                blocks.push(paragraph(&self.0, &now, part)?);
            }
            json!({"ID":doc_id,"Spec":"2","Type":"NodeDocument","Properties":{"id":doc_id,"type":"doc","updated":now},"Children":blocks})
        };
        if !root["Properties"].is_null() && !root["Properties"].is_object() {
            return Err(invalid());
        }
        root["Properties"]["title"] = json!(title);
        if initialize {
            let raw = serde_json::to_string(&root).map_err(|_| invalid())?;
            let changed = self.0.execute(
                "UPDATE notes SET structure=? WHERE id=? AND revision=? AND structure IS NULL",
                params![raw, id, revision],
            )?;
            if changed == 0 {
                return Err(Error::Conflict);
            }
        }
        Ok(root)
    }
    pub fn edit(&self, id: i64, revision: i64, edits: Vec<Edit>) -> Result<i64> {
        if edits.is_empty() || edits.len() > 4096 {
            return Err(invalid());
        }
        let mut root = self.document(id, revision)?;
        let now = stamp(&self.0)?;
        touch(&mut root, &now)?;
        for edit in edits {
            let blocks = root["Children"].as_array_mut().ok_or_else(invalid)?;
            match edit {
                Edit::Format {
                    path,
                    start,
                    end,
                    style,
                } => crate::format::format(&mut root, &path, start, end, &style, &now)?,
                Edit::Bookmark { index, label } => {
                    if label.len() > 1024 || label.contains('\0') {
                        return Err(invalid());
                    }
                    let node = if let Some(i) = index {
                        blocks.get_mut(i).ok_or_else(invalid)?
                    } else {
                        &mut root
                    };
                    if !node["ID"].is_string() {
                        return Err(invalid());
                    }
                    touch(node, &now)?;
                    if label.trim().is_empty() {
                        node["Properties"]
                            .as_object_mut()
                            .ok_or_else(invalid)?
                            .remove("bookmark");
                    } else {
                        node["Properties"]["bookmark"] = json!(label.trim())
                    }
                }
                Edit::Tag { index, label } => {
                    let label = label.trim().trim_matches('#');
                    if label.is_empty() || label.contains(['#', '\0', '\n']) || label.len() > 1024 {
                        return Err(invalid());
                    }
                    let block = blocks.get_mut(index).ok_or_else(invalid)?;
                    if !matches!(
                        block["Type"].as_str(),
                        Some("NodeParagraph" | "NodeHeading")
                    ) {
                        return Err(invalid());
                    }
                    touch(block, &now)?;
                    if block["Children"].is_null() {
                        block["Children"] = json!([])
                    }
                    block["Children"].as_array_mut().ok_or_else(invalid)?.push(json!({"Type":"NodeTextMark","TextMarkType":"tag","TextMarkTextContent":label}));
                }
                Edit::Text { path, text } => edit_text(&mut root, &path, &text, &now)?,
                Edit::Insert {
                    index,
                    text,
                    level: n,
                } => {
                    if index > blocks.len() {
                        return Err(invalid());
                    }
                    let mut node = paragraph(&self.0, &now, &text)?;
                    level(&mut node, n)?;
                    blocks.insert(index, node);
                }
                Edit::Delete { index } => {
                    if index >= blocks.len() {
                        return Err(invalid());
                    }
                    blocks.remove(index);
                    if blocks.is_empty() {
                        blocks.push(paragraph(&self.0, &now, "")?)
                    }
                }
                Edit::Move { index, to } => {
                    if index >= blocks.len() || to >= blocks.len() {
                        return Err(invalid());
                    }
                    let block = blocks.remove(index);
                    blocks.insert(to, block);
                }
                Edit::Heading { index, level: n } => {
                    let block = blocks.get_mut(index).ok_or_else(invalid)?;
                    level(block, n)?;
                    touch(block, &now)?;
                }
                Edit::Reference {
                    index,
                    target,
                    label,
                } => {
                    let block = blocks.get_mut(index).ok_or_else(invalid)?;
                    if !matches!(
                        block["Type"].as_str(),
                        Some("NodeParagraph" | "NodeHeading")
                    ) || target.is_empty()
                    {
                        return Err(invalid());
                    }
                    touch(block, &now)?;
                    if block["Children"].is_null() {
                        block["Children"] = json!([])
                    }
                    block["Children"].as_array_mut().ok_or_else(invalid)?.push(json!({
         "Type":"NodeTextMark","TextMarkType":"block-ref","TextMarkBlockRefID":target,
         "TextMarkBlockRefSubtype":"s","TextMarkTextContent":label
      }));
                }
            }
        }
        let raw = serde_json::to_string(&root).map_err(|_| invalid())?;
        let (_, draft) = siyuan::parse(&raw)?;
        self.write_revision(id, revision, draft, Some(raw))
    }
    pub(crate) fn write_revision(
        &self,
        id: i64,
        revision: i64,
        d: Draft,
        structure: Option<String>,
    ) -> Result<i64> {
        check(&d)?;
        let changed = self.0.execute(
            "UPDATE notes SET title=?,body=?,structure=?,revision=revision+1,updated=unixepoch()
    WHERE id=? AND revision=? AND trash=0",
            params![d.title, d.body, structure, id, revision],
        )?;
        if changed == 0 {
            return Err(Error::Conflict);
        }
        Ok(revision + 1)
    }
}
