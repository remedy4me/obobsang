//! Stored relation values. Target IDs identify rows in another view, not
//! bound documents. Only blockIDs are authoritative; contents is render data.
use super::{array, text};
use crate::{Error, Result, blocks};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

const INVALID: Error = Error::Invalid("关联单元格地址、值或时间戳无效");
const DUPLICATE: Error = Error::Invalid("关联单元格、源行或已选目标重复");

fn id(value: &str) -> Result<&str> {
    if value.is_empty() || value.trim() != value || value.chars().any(char::is_control) {
        return Err(INVALID);
    }
    Ok(value)
}

fn list(value: &Value) -> Result<&[Value]> {
    match value {
        Value::Null => Ok(&[]),
        Value::Array(items) => Ok(items),
        _ => Err(INVALID),
    }
}

fn unique<'a>(items: impl ExactSizeIterator<Item = &'a str>) -> Result<()> {
    if items.len() <= 1 {
        for item in items {
            id(item)?;
        }
        return Ok(());
    }
    let mut seen = HashSet::with_capacity(items.len());
    for item in items {
        if !seen.insert(id(item)?) {
            return Err(DUPLICATE);
        }
    }
    Ok(())
}

// The Go decoder also matches JSON fields case-insensitively. Never
// overwrite an alias by adding a second spelling of the same field.
fn aliases(value: &Value, fields: &[&str]) -> bool {
    value.as_object().is_some_and(|m| {
        m.keys()
            .any(|k| fields.iter().any(|&f| k != f && k.eq_ignore_ascii_case(f)))
    })
}

fn timestamps(cell: &Value) -> Result<()> {
    if aliases(
        cell,
        &["id", "keyID", "blockID", "type", "createdAt", "updatedAt"],
    ) {
        return Err(INVALID);
    }
    for key in ["createdAt", "updatedAt"] {
        if cell.get(key).is_some_and(|v| !v.is_i64()) {
            return Err(INVALID);
        }
    }
    Ok(())
}

// Build one validated index. Writers need the slot; readers borrow the
// target slice directly without copying any row or target IDs.
fn positions<'a, T>(
    column: &'a Value,
    entry: impl Fn(usize, &'a [Value]) -> T,
) -> Result<HashMap<&'a str, T>> {
    let field = id(text(&column["key"]["id"]))?;
    if column["key"]["type"] != "relation" {
        return Err(INVALID);
    }
    let values = list(&column["values"])?;
    let mut cells = HashSet::with_capacity(values.len());
    let mut rows = HashMap::with_capacity(values.len());
    for (i, cell) in values.iter().enumerate() {
        let row = id(text(&cell["blockID"]))?;
        let address = id(text(&cell["id"]))?;
        if !cells.insert(address) {
            return Err(DUPLICATE);
        }
        timestamps(cell)?;
        let relation = &cell["relation"];
        if cell["type"] != "relation"
            || cell["keyID"] != field
            || cell.get("isDetached").is_some_and(|v| v != false)
            || !(relation.is_null() || relation.is_object())
            || list(&relation["contents"])?
                .iter()
                .any(|item| !item.is_object() && !item.is_null())
            || aliases(relation, &["blockIDs", "contents"])
            || aliases(
                cell,
                &[
                    "relation",
                    "renderedContent",
                    "hasRenderTemplate",
                    "isDetached",
                ],
            )
            || cell.get("renderedContent").is_some_and(|v| !v.is_string())
            || cell
                .get("hasRenderTemplate")
                .is_some_and(|v| !v.is_boolean())
        {
            return Err(INVALID);
        }
        let targets = list(&relation["blockIDs"])?;
        unique(targets.iter().map(text))?;
        if rows.insert(row, entry(i, targets)).is_some() {
            return Err(DUPLICATE);
        }
    }
    Ok(rows)
}

pub(super) fn read(column: &Value) -> Result<HashMap<&str, &[Value]>> {
    positions(column, |_, targets| targets)
}

pub(super) fn update(
    db: &Connection,
    doc: &mut Value,
    field: &str,
    updates: &[(String, Vec<String>)],
    now: i64,
) -> Result<()> {
    write(db, doc, field, updates, now, false)
}

pub(super) fn update_back(
    db: &Connection,
    doc: &mut Value,
    field: &str,
    updates: &[(String, Vec<String>)],
    now: i64,
) -> Result<()> {
    write(db, doc, field, updates, now, true)
}

fn set_updated(cell: &mut Value, now: i64) {
    cell["updatedAt"] = json!(if cell["createdAt"] == now {
        now + 1000
    } else {
        now
    });
}

fn touch_primary(doc: &mut Value, updates: &[(String, Vec<String>)], now: i64) -> Result<()> {
    let columns = array(&doc["keyValues"]);

    let mut primary = columns
        .iter()
        .enumerate()
        .filter(|(_, c)| c["key"]["type"] == "block");
    let (p, blocks) = primary.next().ok_or(INVALID)?;
    if primary.next().is_some() {
        return Err(DUPLICATE);
    }
    let mut pending: HashMap<_, _> = updates
        .iter()
        .map(|(row, _)| (row.as_str(), false))
        .collect();
    let mut changed = Vec::with_capacity(updates.len());
    for (i, cell) in list(&blocks["values"])?.iter().enumerate() {
        if let Some(seen) = pending.get_mut(text(&cell["blockID"])) {
            if *seen {
                return Err(DUPLICATE);
            }
            *seen = true;
            if cell["type"] != "block"
                || !cell["block"].is_object()
                || aliases(&cell["block"], &["updated"])
                || cell["block"].get("updated").is_some_and(|v| !v.is_i64())
            {
                return Err(INVALID);
            }
            timestamps(cell)?;
            changed.push(i);
        }
    }
    if changed.len() != updates.len() {
        return Err(Error::Invalid("关联单元格缺少源行"));
    }
    for i in changed {
        let cell = &mut doc["keyValues"][p]["values"][i];
        cell["block"]["updated"] = json!(now);
        set_updated(cell, now);
    }

    Ok(())
}

enum Slot {
    Existing(usize),
    New(String),
}

// Stage all validation and ID allocation before changing either the relation
// or its source primary row. The caller commits both databases together.
fn write(
    db: &Connection,
    doc: &mut Value,
    field: &str,
    updates: &[(String, Vec<String>)],
    now: i64,
    back: bool,
) -> Result<()> {
    if updates.is_empty() {
        return Ok(());
    }
    now.checked_add(1000).ok_or(INVALID)?;
    let columns = doc["keyValues"].as_array().ok_or(INVALID)?;
    let mut matching = columns
        .iter()
        .enumerate()
        .filter(|(_, c)| c["key"]["id"] == field);
    let (index, column) = matching.next().ok_or(INVALID)?;
    if matching.next().is_some() {
        return Err(DUPLICATE);
    }
    let rows = positions(column, |i, _| i)?;
    unique(updates.iter().map(|(row, _)| row.as_str()))?;
    let mut stamp = None;
    let mut edits = Vec::with_capacity(updates.len());
    for (row, targets) in updates {
        unique(targets.iter().map(String::as_str))?;
        if let Some(&pos) = rows.get(row.as_str()) {
            edits.push(Slot::Existing(pos));
        } else {
            if stamp.is_none() {
                stamp = Some(blocks::stamp(db)?);
            }
            edits.push(Slot::New(blocks::new_id(
                db,
                stamp.as_deref().ok_or(INVALID)?,
            )?));
        }
    }
    // Scan other fields once, storing IDs for this column only.
    let mut used: HashSet<_> = array(&column["values"])
        .iter()
        .map(|c| text(&c["id"]))
        .collect();
    for slot in &edits {
        if let Slot::New(address) = slot
            && !used.insert(address.as_str())
        {
            return Err(DUPLICATE);
        }
    }
    if columns
        .iter()
        .filter(|c| c["key"]["id"] != field)
        .flat_map(|c| array(&c["values"]))
        .any(|cell| used.contains(text(&cell["id"])))
    {
        return Err(DUPLICATE);
    }
    if !back {
        touch_primary(doc, updates, now)?;
    }
    let values = &mut doc["keyValues"][index]["values"];
    if values.is_null() {
        *values = json!([]);
    }
    let cells = values.as_array_mut().ok_or(INVALID)?;
    for ((row, targets), slot) in updates.iter().zip(edits) {
        let cell = match slot {
            Slot::Existing(pos) => &mut cells[pos],
            Slot::New(address) => {
                cells.push(json!({"id":address,"keyID":field,"blockID":row,"type":"relation","createdAt":now,"updatedAt":now+1000}));
                cells.last_mut().ok_or(INVALID)?
            }
        };
        // Native back-links touch updatedAt on removal, not on append.
        if !back || array(&cell["relation"]["blockIDs"]).len() > targets.len() {
            set_updated(cell, now);
        }
        let fields = cell.as_object_mut().ok_or(INVALID)?;
        fields.remove("renderedContent");
        fields.remove("hasRenderTemplate");
        let relation = &mut cell["relation"];
        // Go's RemoveDuplicatedElem returns nil for the empty forward list;
        // RemoveElem returns a non-nil empty slice for a cleared backlink.
        relation["blockIDs"] = if targets.is_empty() && !back {
            Value::Null
        } else {
            json!(targets)
        };
        relation["contents"] = Value::Null;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Value {
        json!({"keyValues":[
            {"key":{"id":"name","type":"block"},"values":[
                {"id":"p","blockID":"a","type":"block","createdAt":20,"block":{"content":"A","updated":2}},
                {"id":"q","blockID":"b","type":"block","createdAt":1,"block":{"content":"B"}},
                {"id":"r","blockID":"c","type":"block","block":{"content":"C"}}
            ]},
            {"key":{"id":"links","type":"relation"},"values":[
                {"id":"v","keyID":"links","blockID":"a","type":"relation","createdAt":1,"updatedAt":2,"extension":9,
                 "renderedContent":"old","hasRenderTemplate":true,
                 "relation":{"blockIDs":["y","x"],"contents":[{"blockID":"stale"}],"extra":{"keep":true}}}
            ]}
        ]})
    }

    fn edit(row: &str, links: &[&str]) -> (String, Vec<String>) {
        (row.into(), links.iter().map(|s| s.to_string()).collect())
    }

    #[test]
    fn forward_preserves_order_identity_and_metadata() {
        let db = Connection::open_in_memory().unwrap();
        let mut doc = fixture();
        let untouched = doc["keyValues"][0]["values"][2].clone();
        let column = &doc["keyValues"][1];
        let rows = read(column).unwrap();
        let (&row, &ids) = rows.get_key_value("a").unwrap();
        let first = &column["values"][0];
        assert!(std::ptr::eq(row, text(&first["blockID"])));
        assert!(std::ptr::eq(ids, array(&first["relation"]["blockIDs"])));
        assert_eq!(ids, ["y", "x"]);
        update(
            &db,
            &mut doc,
            "links",
            &[edit("b", &["z"]), edit("a", &["x", "y"])],
            20,
        )
        .unwrap();
        let primary = &doc["keyValues"][0]["values"];
        assert_eq!(primary[0]["block"]["updated"], 20);
        assert_eq!(primary[0]["updatedAt"], 1020);
        assert_eq!(primary[1]["updatedAt"], 20);
        assert_eq!(primary[2], untouched);
        let cells = &doc["keyValues"][1]["values"];
        assert_eq!(
            cells[0],
            json!({"id":"v","keyID":"links","blockID":"a","type":"relation",
            "createdAt":1,"updatedAt":20,"extension":9,"relation":{"blockIDs":["x","y"],"contents":null,"extra":{"keep":true}}})
        );
        let id = cells[1]["id"].clone();
        assert_eq!(text(&id).len(), 22);
        assert_eq!(
            cells[1],
            json!({"id":id,"keyID":"links","blockID":"b","type":"relation",
            "createdAt":20,"updatedAt":1020,"relation":{"blockIDs":["z"],"contents":null}})
        );
        update(&db, &mut doc, "links", &[edit("b", &[])], 30).unwrap();
        let v = &doc["keyValues"][1]["values"][1];
        assert_eq!(v["id"], id);
        assert_eq!(v["updatedAt"], 30);
        assert_eq!(v["relation"], json!({"blockIDs":null,"contents":null}));
        assert!(read(&doc["keyValues"][1]).unwrap()["b"].is_empty());
    }

    #[test]
    fn reverse_append_and_remove_use_native_timestamp_and_empty_list_rules() {
        let db = Connection::open_in_memory().unwrap();
        let mut doc = fixture();
        let primary = doc["keyValues"][0].clone();
        update_back(
            &db,
            &mut doc,
            "links",
            &[edit("a", &["y", "x", "z"]), edit("b", &["z"])],
            20,
        )
        .unwrap();
        let cells = &doc["keyValues"][1]["values"];
        assert_eq!(cells[0]["updatedAt"], 2);
        assert_eq!(cells[1]["updatedAt"], 1020);
        assert_eq!(read(&doc["keyValues"][1]).unwrap()["a"], ["y", "x", "z"]);
        update_back(
            &db,
            &mut doc,
            "links",
            &[edit("a", &["x", "z"]), edit("b", &[])],
            30,
        )
        .unwrap();
        let cells = &doc["keyValues"][1]["values"];
        assert_eq!(cells[0]["updatedAt"], 30);
        assert_eq!(cells[1]["updatedAt"], 30);
        assert_eq!(cells[1]["relation"], json!({"blockIDs":[],"contents":null}));
        assert_eq!(doc["keyValues"][0], primary);
    }

    #[test]
    fn absent_and_null_storage_can_be_filled_without_reading_render_data() {
        let db = Connection::open_in_memory().unwrap();
        let mut doc = fixture();
        doc["keyValues"][1]["values"] = Value::Null;
        assert!(read(&doc["keyValues"][1]).unwrap().is_empty());
        update(
            &db,
            &mut doc,
            "links",
            &[edit("a", &["x"]), edit("b", &["y"])],
            25,
        )
        .unwrap();
        let cells = &mut doc["keyValues"][1]["values"];
        assert_ne!(cells[0]["id"], cells[1]["id"]);
        cells[0]["relation"] = Value::Null;
        cells[1]["relation"] = json!({"contents":[{"blockID":"stale"}]});
        assert!(
            read(&doc["keyValues"][1])
                .unwrap()
                .values()
                .all(|ids| ids.is_empty())
        );
        update(&db, &mut doc, "links", &[edit("a", &["z"])], 35).unwrap();
        assert_eq!(read(&doc["keyValues"][1]).unwrap()["a"], ["z"]);
    }

    #[test]
    fn invalid_cells_and_batches_reject_before_writing() {
        let db = Connection::open_in_memory().unwrap();
        for (key, value) in [
            ("id", json!("")),
            ("keyID", json!("other")),
            ("blockID", json!(" a ")),
            ("createdAt", json!("1")),
            ("isDetached", json!(true)),
            ("relation", json!([])),
            ("relation", json!({"blockIds":["x"]})),
            ("relation", json!({"blockIDs":false})),
            ("relation", json!({"blockIDs":["x","x"]})),
            ("relation", json!({"blockIDs":[""]})),
            ("relation", json!({"blockIDs":[1]})),
            ("relation", json!({"contents":"x"})),
        ] {
            let mut doc = fixture();
            doc["keyValues"][1]["values"][0][key] = value;
            assert!(read(&doc["keyValues"][1]).is_err(), "{key}");
        }
        for (key, value) in [("id", "new"), ("blockID", "b")] {
            let mut doc = fixture();
            let v = doc["keyValues"][1]["values"].as_array_mut().unwrap();
            let mut copy = v[0].clone();
            copy[key] = json!(value);
            v.push(copy);
            assert!(read(&doc["keyValues"][1]).is_err());
        }
        for last in [
            edit("missing", &["x"]),
            edit("a", &[]),
            edit("b", &["x", "x"]),
            edit("b", &[" "]),
        ] {
            let mut doc = fixture();
            assert!(update(&db, &mut doc, "links", &[edit("a", &[]), last], 20).is_err());
            assert_eq!(doc, fixture());
        }
    }
}
