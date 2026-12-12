use super::{
    BAD, DUPLICATE, SCOPE, expect_revision, keys, load_target, owner, raw_document, required_string,
};
use crate::{Draft, Error, Result, Store, api::bookmarks, attributes, blocks, siyuan};
use rusqlite::Connection;
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};

type Props = BTreeMap<String, String>;
type Patches = BTreeMap<String, Props>;
const PROTECTED: Error = Error::Invalid("属性名无效、属性受保护或目标不是可编辑块");

#[derive(Default)]
struct Batch {
    scope: Option<Option<i64>>,
    docs: BTreeMap<i64, (i64, Patches)>,
    count: usize,
}

impl Batch {
    fn add(&mut self, db: &Connection, id: &str, attrs: Props, request: &Value) -> Result<()> {
        let row = owner(db, id)?;
        self.count += attrs.len();
        if self.count > 4096 || attrs.is_empty() {
            return Err(BAD);
        }
        if !self.docs.contains_key(&row) {
            if self.docs.len() >= 500 {
                return Err(BAD);
            }
            let note = load_target(db, row)?;
            if self
                .scope
                .replace(note.book.workspace)
                .is_some_and(|old| old != note.book.workspace)
            {
                return Err(SCOPE);
            }
            self.docs.insert(row, (note.revision, Patches::new()));
        }
        let (revision, edits) = self.docs.get_mut(&row).ok_or(BAD)?;
        expect_revision(request, *revision)?;
        if edits.insert(id.into(), attrs).is_some() {
            return Err(DUPLICATE);
        }
        Ok(())
    }
    fn parse(&mut self, db: &Connection, item: &Value) -> Result<()> {
        keys(item, &["id", "attrs", "ifRevision"])?;
        let id = required_string(item, "id")?;
        let mut values = Props::new();
        for (key, v) in item["attrs"].as_object().ok_or(BAD)? {
            if key != "bookmark" && !attributes::editable(key) {
                return Err(PROTECTED);
            }
            let value = match v {
                Value::Null => "",
                Value::String(text) => text,
                _ => return Err(BAD),
            };
            if key == "bookmark" && !value.trim().is_empty() {
                label(value)?;
            }
            // The native API trims but, unlike the desktop alias editor,
            // preserves repeated aliases and spaces after commas.
            values.insert(key.to_owned(), attributes::encode("memo", value)?);
        }
        self.add(db, id, values, item)
    }
}

fn label(text: &str) -> Result<&str> {
    let text = text.trim();
    if text.is_empty() || text.len() > 1024 || text.contains(char::is_control) {
        return Err(BAD);
    }
    Ok(text)
}

fn apply(node: &mut Value, edits: &Patches, now: &str, seen: &mut HashSet<String>) -> Result<bool> {
    let mut changed = false;
    if let Some(id) = node["ID"].as_str()
        && let Some(patch) = edits.get(id)
    {
        let id = id.to_owned();
        // Inline or custom descendants may have forged a second occurrence
        // hidden from the block-only traversal. Reject the complete batch.
        if !seen.insert(id.clone()) {
            return Err(DUPLICATE);
        }
        if node["Properties"].get("id").is_some_and(|v| v != &id) {
            return Err(PROTECTED);
        }
        if node["Properties"].is_null() {
            node["Properties"] = Value::Object(Default::default());
        }
        let props = node["Properties"].as_object_mut().ok_or(PROTECTED)?;
        for (name, value) in patch {
            if props.get(name).is_some_and(|v| !v.is_string()) {
                return Err(PROTECTED);
            }
            if value.is_empty() {
                changed |= props.remove(name).is_some()
            } else if props.get(name).and_then(Value::as_str) != Some(value.as_str()) {
                props.insert(name.clone(), Value::String(value.clone()));
                changed = true;
            }
        }
        if changed {
            blocks::touch(node, now)?
        }
    }
    if let Some(children) = node.get_mut("Children").and_then(Value::as_array_mut) {
        for child in children {
            changed |= apply(child, edits, now, seen)?
        }
    }
    Ok(changed)
}

pub(super) fn write(store: &Store, db: &Connection, path: &str, body: &Value) -> Result<Value> {
    let mut batch = Batch::default();
    match path {
        "/api/attr/setBlockAttrs" => batch.parse(db, body)?,
        "/api/attr/batchSetBlockAttrs" => {
            keys(body, &["blockAttrs"])?;
            let list = body["blockAttrs"].as_array().ok_or(BAD)?;
            if list.is_empty() || list.len() > 500 {
                return Err(BAD);
            }
            for item in list {
                batch.parse(db, item)?
            }
        }
        _ => {
            let (old, new) = if path == "/api/bookmark/renameBookmark" {
                keys(body, &["oldBookmark", "newBookmark"])?;
                (
                    label(required_string(body, "oldBookmark")?)?,
                    label(required_string(body, "newBookmark")?)?,
                )
            } else {
                keys(body, &["bookmark"])?;
                (label(required_string(body, "bookmark")?)?, "")
            };
            let value = attributes::encode("bookmark", new)?;
            bookmarks::scan(db, |_, hits| {
                for &(node, _, raw) in hits {
                    let name = attributes::decode(raw);
                    if name == old {
                        batch.add(
                            db,
                            node["ID"].as_str().ok_or(BAD)?,
                            Props::from([("bookmark".into(), value.clone())]),
                            body,
                        )?;
                    } else if !new.is_empty() && name == new {
                        return Err(Error::Invalid("目标书签已存在"));
                    }
                }
                Ok(())
            })?;
            if batch.docs.is_empty() {
                return Err(Error::Invalid("找不到匹配的书签"));
            }
        }
    }
    let now = blocks::stamp(db)?;
    let mut remaining = 64 * 1024 * 1024usize;
    for (row, (revision, edits)) in batch.docs {
        let len: usize = db.query_row(
            "SELECT octet_length(structure) FROM notes WHERE id=?",
            [row],
            |r| r.get(0),
        )?;
        remaining = remaining
            .checked_sub(len)
            .ok_or(Error::Invalid("一次批量修改涉及过多文档"))?;
        let mut root = raw_document(db, row)?;
        let mut seen = HashSet::new();
        bookmarks::walk(&root, "", &mut |node, _| {
            let id = node["ID"].as_str().ok_or(PROTECTED)?;
            if edits.contains_key(id) && !seen.insert(id.to_owned()) {
                return Err(DUPLICATE);
            }
            Ok(())
        })?;
        if seen.len() != edits.len() {
            return Err(PROTECTED);
        }
        seen.clear();
        if apply(&mut root, &edits, &now, &mut seen)? {
            let note = store.get(row)?;
            siyuan::write_title(&mut root, &note.title)?;
            blocks::touch(&mut root, &now)?;
            store.write_revision(
                row,
                revision,
                Draft {
                    title: note.title,
                    body: note.body,
                },
                Some(root.to_string()),
            )?;
        }
    }
    Ok(Value::Null)
}
