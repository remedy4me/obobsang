//! Block- and item-level access. Resolve bound rows by their block ID;
//! detached rows use their item or primary value ID, never a path.
use super::{Catalog, Database, INVALID, LIMIT, MAX, UNAVAILABLE, UNSUPPORTED, rows, text};
use crate::{
    Result,
    api::{load, valid},
};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};

pub(super) fn normalize(db: &Connection, doc: &Value, value: &Value) -> Result<Value> {
    let mut result = value.clone();
    let item = &mut result["block"];
    if value["isDetached"] == true {
        let block = item.as_object_mut().ok_or(INVALID)?;
        block.remove("refSubtype");
        block.remove("richBlockDOM");
        if let Some(dom) = crate::av::primary_dom(item) {
            item["richBlockDOM"] = dom.into();
        }
    } else if !matches!(text(&item["refSubtype"]), "d" | "s") {
        let block = text(&value["block"]["id"]);
        let key = format!("custom-sy-av-s-text-{}", text(&doc["id"]));
        item["refSubtype"] = "d".into();
        let mut stmt = db.prepare_cached(
            "SELECT 1 FROM source_blocks s JOIN notes n ON n.id=s.note
             WHERE s.block=? AND n.trash=0 AND instr(n.structure,?)>0",
        )?;
        if stmt.exists((block, &key))? {
            let note = load(db, block)?.ok_or(UNAVAILABLE)?;
            let label = text(&note.find(block)?["Properties"][&key]);
            if label.len() > 4096 {
                return Err(LIMIT);
            }
            if !label.is_empty() {
                item["refSubtype"] = "s".into();
                item["content"] = label.into();
            }
        }
    }
    Ok(result)
}

fn resolve<'a>(
    av: &'a Database,
    item: &str,
    value: &str,
    bound: &str,
) -> Result<Option<&'a Value>> {
    let primary = rows(&av.primary()?["values"]);
    if !bound.is_empty() {
        return Ok(primary
            .iter()
            .find(|v| v["isDetached"] != true && v["block"]["id"] == bound));
    }
    let selected = primary.iter().find(|v| v["blockID"] == item);
    if selected.is_some() || value.is_empty() {
        return Ok(selected);
    }
    let mut matches = primary.iter().filter(|v| v["id"] == value);
    let result = matches.next();
    if matches.next().is_some() {
        return Err(INVALID);
    }
    Ok(result)
}

// Native row inspection returns a transient address for each missing
// scalar. It is neither a persisted cell nor a write capability.
pub(super) fn empty_cell(db: &Connection, key: &Value, item: &str) -> Result<Value> {
    let timestamp = item.get(..14).filter(|_| valid(item)).ok_or(UNSUPPORTED)?;
    let ms = chrono::NaiveDateTime::parse_from_str(timestamp, "%Y%m%d%H%M%S")
        .map_err(|_| UNSUPPORTED)?
        .and_local_timezone(chrono::Local)
        .single()
        .ok_or(UNSUPPORTED)?
        .timestamp_millis();
    let kind = text(&key["type"]);
    let mut cell = json!({"keyID":key["id"],"id":crate::blocks::new_id(db,timestamp)?,"type":kind,"blockID":item,"createdAt":ms,"updatedAt":ms});
    match kind {
        "text" | "url" | "email" | "phone" => cell[kind] = json!({"content":""}),
        "number" => {
            cell[kind] = json!({"content":0,"isNotEmpty":false,"format":"","formattedContent":""})
        }
        "date" => {
            cell[kind] = json!({"content":0,"isNotEmpty":false,"hasEndDate":false,
            "isNotTime":key["date"]["fillSpecificTime"]!=true,"content2":0,"isNotEmpty2":false,"formattedContent":""})
        }
        "select" | "mSelect" | "mAsset" | "rollup" => {}
        "relation" => cell[kind] = json!({"blockIDs":[]}),
        "checkbox" => cell[kind] = json!({"checked":false}),
        _ => return Err(UNSUPPORTED),
    }
    Ok(cell)
}

fn details(db: &Connection, av: &Database, primary: &Value) -> Result<Value> {
    let item = text(&primary["blockID"]);
    let order = rows(&av.doc["keyIDs"])
        .iter()
        .enumerate()
        .map(|(i, id)| (text(id), i))
        .collect::<HashMap<_, _>>();
    let mut fields = vec![];
    for field in av.fields() {
        let key = &field["key"];
        let kind = text(&key["type"]);
        if kind == "lineNumber" {
            continue;
        }
        if matches!(kind, "template" | "rollup" | "relation") || !key["renderTemplate"].is_null() {
            return Err(UNSUPPORTED);
        }
        let cell = match rows(&field["values"]).iter().find(|v| v["blockID"] == item) {
            Some(value) if kind == "block" => normalize(db, &av.doc, value)?,
            Some(value) => value.clone(),
            None => empty_cell(db, key, item)?,
        };
        fields.push(json!({"key":key,"values":[cell]}));
    }
    fields.sort_by_key(|kv| {
        order
            .get(text(&kv["key"]["id"]))
            .copied()
            .unwrap_or(usize::MAX)
    });
    let mut positions = vec![];
    for view in av.views() {
        if !view["group"].is_null() {
            return Err(UNSUPPORTED);
        }
        let ids = rows(&view["itemIds"]);
        let previous = ids
            .iter()
            .position(|id| id == item)
            .and_then(|i| i.checked_sub(1))
            .map_or("", |i| text(&ids[i]));
        positions.push(json!({"viewID":view["id"],"previousID":previous,"groups":null}));
    }
    Ok(
        json!({"avID":av.doc["id"],"avName":av.name(),"blockIDs":av.mirrors(),
        "customColors":av.doc["customColors"],"keyValues":fields,"itemPositions":positions}),
    )
}

type Targets = BTreeSet<(i64, String, String)>;

fn backlinks(
    db: &Connection,
    catalog: &Catalog,
    targets: Targets,
    budget: &mut usize,
) -> Result<Value> {
    let mut items = vec![];
    let mut remaining = MAX;
    for (id, carriers) in &catalog.entries {
        let workspace = carriers[0].workspace;
        if !targets.iter().any(|(ws, _, _)| *ws == workspace) {
            continue;
        }
        let Some(av) = catalog.visible(db, id, budget)? else {
            continue;
        };
        let mut links: BTreeMap<&str, Vec<Value>> = BTreeMap::new();
        for kv in av.fields() {
            let key = &kv["key"];
            if key["type"] != "relation" {
                continue;
            }
            let dest = text(&key["relation"]["avID"]);
            for (ws, target, item) in &targets {
                if workspace != *ws || target != dest {
                    continue;
                }
                for cell in rows(&kv["values"]) {
                    if rows(&cell["relation"]["blockIDs"])
                        .iter()
                        .any(|v| v == item)
                    {
                        let relation = json!({"keyID":key["id"],"keyName":key["name"],"targetAvID":dest,"targetItemID":item});
                        remaining = remaining
                            .checked_sub(relation.to_string().len())
                            .ok_or(LIMIT)?;
                        links
                            .entry(text(&cell["blockID"]))
                            .or_default()
                            .push(relation)
                    }
                }
            }
        }
        if links.is_empty() {
            continue;
        }
        let mut paths = vec![];
        for c in carriers {
            let doc = load(db, &c.id)?.ok_or(UNAVAILABLE)?;
            paths.push((doc.path(db, true)?, &c.book, &c.id))
        }
        paths.sort();
        let ids = paths.iter().map(|(_, _, id)| id).collect::<Vec<_>>();
        let (path, book, carrier) = &paths[0];
        for row in rows(&av.primary()?["values"]) {
            let item = text(&row["blockID"]);
            let Some(relations) = links.remove(item) else {
                continue;
            };
            let block = &row["block"];
            let link = json!({"avID":id,"avName":av.name(),"blockIDs":ids,"databaseBlockID":carrier,
                "boxID":book,"databasePath":path,"itemID":item,"valueID":text(&row["id"]),
                "title":block["content"],"icon":text(&block["icon"]),"boundBlockID":text(&block["id"]),
                "isDetached":row["isDetached"]==true||text(&block["id"]).is_empty(),"relations":relations});
            remaining = remaining.checked_sub(link.to_string().len()).ok_or(LIMIT)?;
            items.push(link)
        }
    }
    items.sort_by(|a, b| {
        ["avName", "title", "itemID"]
            .iter()
            .map(|k| text(&a[*k]))
            .cmp(["avName", "title", "itemID"].iter().map(|k| text(&b[*k])))
    });
    Ok(json!({"total":items.len(),"items":items}))
}

pub(super) fn query(db: &Connection, v: &Value, links: bool) -> Result<Value> {
    if super::optional_bool(v, "automaticRefresh")? || !v["relationContext"].is_null() {
        return Err(UNSUPPORTED);
    }
    let block = super::field(v, "blockID")?;
    let item = text(&v["itemID"]);
    let value = text(&v["valueID"]);
    let av = text(&v["avID"]);
    if !block.is_empty() && (av.is_empty() || (item.is_empty() && value.is_empty())) {
        return Err(UNAVAILABLE);
    }
    let mut bound = "";
    let mut keys = vec![];
    if !av.is_empty() && (!item.is_empty() || !value.is_empty()) {
        keys.push(av.to_owned());
    } else {
        bound = text(&v["id"]);
        if valid(bound)
            && let Some(doc) = load(db, bound)?
        {
            keys.extend(
                text(&doc.find(bound)?["Properties"]["custom-avs"])
                    .split(',')
                    .filter(|id| valid(id))
                    .map(str::to_owned),
            );
        }
    }
    if keys.len() > 64 {
        return Err(LIMIT);
    }
    let catalog = Catalog::read(db)?;
    let mut budget = 64usize << 20;
    let mut remaining = MAX;
    let mut results = vec![];
    let mut targets = Targets::new();
    for id in keys {
        let Some(av) = catalog.get(db, &id, &mut budget)? else {
            continue;
        };
        if !block.is_empty() {
            av.current(block, "")?;
        }
        let Some(row) = resolve(&av, item, value, bound)? else {
            continue;
        };
        if links {
            targets.insert((av.carriers[0].workspace, id, text(&row["blockID"]).into()));
        } else {
            let entry = details(db, &av, row)?;
            remaining = remaining
                .checked_sub(entry.to_string().len())
                .ok_or(LIMIT)?;
            results.push(entry)
        }
    }
    if links {
        backlinks(db, &catalog, targets, &mut budget)
    } else {
        Ok(Value::Array(results))
    }
}
