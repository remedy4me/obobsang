//! Local read-only subset of the AV API. All resolution and projection run
//! in Store::api's read transaction. Never repair, execute or save an AV.
mod catalog;
mod details;
mod edits;
mod order;
mod render;
mod schema;
mod search;
pub(crate) use render::sort_av_rows;
pub(super) use search::similarity;

use super::{INVALID_ID, bad_type, optional_bool, required_string, string_array, valid};
use crate::{Error, Result};
use catalog::{Catalog, Database};
use rusqlite::Connection;
use serde_json::{Map, Value, json};
use std::collections::HashMap;

const INVALID: Error = Error::Invalid("数据库结构不受支持或存在歧义");
const LIMIT: Error = Error::Invalid("数据库查询超出本地接口限制");
const MISSING_AV: &str = "attribute view not found";
const UNAVAILABLE: Error = Error::Invalid(MISSING_AV);
const UNSUPPORTED: Error = Error::Invalid("暂不支持该数据库查询方式");
const MAX: usize = 16 << 20;

fn rows(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}
fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}
fn field<'a>(v: &'a Value, key: &str) -> Result<&'a str> {
    if v[key].is_null() {
        Ok("")
    } else {
        required_string(v, key)
    }
}
fn checked(value: Value) -> Result<Value> {
    if value.to_string().len() > MAX {
        return Err(LIMIT);
    }
    Ok(value)
}
fn number(v: &Value, key: &str, default: usize) -> Result<usize> {
    if v[key].is_null() {
        return Ok(default);
    }
    let n = v[key]
        .as_f64()
        .ok_or_else(|| bad_type(key, &v[key], "float64"))?;
    if n > i32::MAX as f64 {
        return Err(LIMIT);
    }
    Ok(if n < 1.0 { default } else { n as usize })
}

fn selected_keys<'a>(v: &'a Value, op: &str) -> Result<Vec<&'a str>> {
    if op != "getAttributeViewKeysByID" {
        return Ok(vec![]);
    }
    string_array(v, "keyIDs", true).map_err(|e| match e {
        Error::Api { code, msg, data } => Error::Api {
            code,
            msg: msg
                .trim_start_matches("Field [keyIDs] has an invalid type: ")
                .to_owned(),
            data,
        },
        other => other,
    })
}

fn keys(av: Option<&Database>, op: &str, v: &Value) -> Result<Value> {
    let ids = selected_keys(v, op)?;
    let filter = op.starts_with("search");
    let word = if filter {
        required_string(v, "keyword")?.to_lowercase()
    } else {
        String::new()
    };
    let mut list = vec![];
    let mut budget = MAX;
    if let Some(av) = av {
        for kv in av.fields() {
            let k = &kv["key"];
            let ty = text(&k["type"]);
            if filter
                && (!text(&k["name"]).to_lowercase().contains(&word)
                    || if op == "searchAttributeViewRelationKey" {
                        ty != "relation" || k["relation"].is_null()
                    } else {
                        matches!(ty, "rollup" | "lineNumber")
                    })
            {
                continue;
            }
            let copies = if ids.is_empty() {
                1
            } else {
                ids.iter().filter(|id| k["id"] == **id).count()
            };
            if copies > 0 {
                budget = budget
                    .checked_sub(k.to_string().len() * copies)
                    .ok_or(LIMIT)?;
                list.extend(std::iter::repeat_n(k, copies));
            }
        }
    }
    Ok(if filter {
        json!({"keys":list})
    } else {
        json!(list)
    })
}

fn mapping(av: Option<&Database>, v: &Value, to_item: bool) -> Result<Value> {
    let ids = string_array(v, if to_item { "blockIDs" } else { "itemIDs" }, true)?;
    let mut out: Map<String, Value> = ids.into_iter().map(|id| (id.into(), json!(""))).collect();
    if let Some(av) = av {
        for value in rows(&av.primary()?["values"]) {
            let block = text(&value["block"]["id"]);
            let item = text(&value["blockID"]);
            let (from, to) = if to_item {
                (block, item)
            } else {
                (item, block)
            };
            if let Some(entry) = out.get_mut(from) {
                *entry = to.into()
            }
        }
    }
    Ok(Value::Object(out))
}

fn primary(db: &Connection, av: &Database, v: &Value) -> Result<Value> {
    let page = number(v, "page", 1)?;
    let size = number(v, "pageSize", 16)?;
    if size > 500 {
        return Err(LIMIT);
    }
    let word = field(v, "keyword")?.to_lowercase();
    // Non-array or non-string block IDs are ignored by the native endpoint.
    let ids = rows(&v["blockIDs"])
        .iter()
        .filter_map(Value::as_str)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>();
    if ids.len() > 500 {
        return Err(LIMIT);
    }
    let column = av.primary()?;
    let values = rows(&column["values"]);
    let (selected, total) = if ids.is_empty() {
        let mut items = values
            .iter()
            .filter(|x| {
                word.is_empty() || text(&x["block"]["content"]).to_lowercase().contains(&word)
            })
            .collect::<Vec<_>>();
        items.sort_by_cached_key(|v| {
            std::cmp::Reverse((
                v["block"]["updated"].as_i64().unwrap_or(0),
                text(&v["blockID"]),
            ))
        });
        let total = items.len();
        (
            items
                .into_iter()
                .skip((page - 1).saturating_mul(size))
                .take(size)
                .collect::<Vec<_>>(),
            total,
        )
    } else {
        let by_id = values
            .iter()
            .map(|v| (text(&v["blockID"]), v))
            .collect::<HashMap<_, _>>();
        let selected = ids
            .iter()
            .filter_map(|id| by_id.get(id).copied())
            .collect::<Vec<_>>();
        let total = selected.len();
        (selected, total)
    };
    let mut data = json!({"key":column["key"]});
    if !selected.is_empty() {
        let mut out = vec![];
        let mut budget = MAX;
        for item in selected {
            budget = budget.checked_sub(item.to_string().len()).ok_or(LIMIT)?;
            out.push(details::normalize(db, &av.doc, item)?)
        }
        data["values"] = Value::Array(out);
    }
    Ok(json!({"name":av.name(),"blockIDs":av.mirrors(),"rows":data,"total":total}))
}

fn field_views(av: &Database, key: &str) -> Result<Value> {
    let mut views = vec![];
    for view in av.views() {
        let layout = text(&view["type"]);
        let list = match layout {
            "table" | "list" | "calendar" => "columns",
            "gallery" | "kanban" => "fields",
            _ => return Err(UNSUPPORTED),
        };
        let field = rows(&view[layout][list])
            .iter()
            .find(|f| f["id"] == key)
            .ok_or_else(|| Error::Api {
                code: -1,
                msg: format!("field [{key}] not found in view [{}]", text(&view["id"])),
                data: Value::Null,
            })?;
        views.push(json!({"id":view["id"],"name":view["name"],"type":layout,"icon":view["icon"],"hidden":field["hidden"]==true}))
    }
    Ok(json!({"views":if views.is_empty(){None}else{Some(views)}}))
}

pub(super) fn query(db: &Connection, op: &str, v: &Value) -> Result<Value> {
    let key = match op {
        "renderAttributeView" => return checked(render::render(db, v)?.0),
        "searchAttributeView" => return checked(search::by_name(db, v)?),
        "getAttributeViewKeys" | "getAttributeViewBacklinks" => {
            return checked(details::query(db, v, op == "getAttributeViewBacklinks")?);
        }
        "getAttributeViewSearchTarget" => return checked(search::target(db, v)?),
        "getAttributeView"
        | "getAttributeViewPrimaryKeyValues"
        | "getAttributeViewFilterSort"
        | "getAttributeViewItemStatuses" => required_string(v, "id")?,
        "getAttributeViewRowSort"
        | "getAttributeViewAddingBlockDefaultValues"
        | "getAttributeViewKeysByID"
        | "getAttributeViewKeysByAvID"
        | "getAttributeViewFieldViews"
        | "getMirrorDatabaseBlocks"
        | "getAttributeViewItemIDsByBoundIDs"
        | "getAttributeViewBoundBlockIDsByItemIDs"
        | "searchAttributeViewRelationKey"
        | "searchAttributeViewRollupDestKeys" => required_string(v, "avID")?,
        _ => return Err(Error::Invalid("暂不支持此接口")),
    };
    if !v["relationDependencyContext"].is_null()
        || !v["relationFieldContext"].is_null()
        || !v["nested"].is_null()
    {
        return Err(UNSUPPORTED);
    }
    if !valid(key) && key.len() > 256 {
        return Err(LIMIT);
    }
    let catalog = Catalog::read(db)?;
    let av = catalog.get(db, key, &mut (64 << 20))?;
    if matches!(op, "getAttributeView" | "getAttributeViewPrimaryKeyValues") {
        let block = field(v, "blockID")?;
        if !block.is_empty() {
            av.as_ref().ok_or(UNAVAILABLE)?.current(block, "")?;
        }
    }
    let result = match op {
        "getAttributeViewRowSort" => order::preview(av.as_ref().ok_or(UNAVAILABLE)?, v)?,
        "getAttributeViewAddingBlockDefaultValues" => {
            let av = av.as_ref().ok_or(UNAVAILABLE)?;
            let block = required_string(v, "blockID")?;
            let view = av.current(block, field(v, "viewID")?)?;
            crate::av::api_defaults(
                db,
                &av.doc,
                view,
                field(v, "groupID")?,
                field(v, "previousID")?,
                field(v, "addingBlockID")?,
            )?
        }
        "getAttributeViewKeysByID"
        | "getAttributeViewKeysByAvID"
        | "searchAttributeViewRollupDestKeys"
        | "searchAttributeViewRelationKey" => keys(av.as_ref(), op, v)?,
        "getMirrorDatabaseBlocks" => {
            json!({"refDefs":av.iter().flat_map(|data|data.mirrors()).map(|id|json!({"refID":id,"defIDs":[]})).collect::<Vec<_>>()})
        }
        "getAttributeViewItemIDsByBoundIDs" | "getAttributeViewBoundBlockIDsByItemIDs" => {
            mapping(av.as_ref(), v, op == "getAttributeViewItemIDsByBoundIDs")?
        }
        "getAttributeViewFilterSort" => {
            let block = required_string(v, "blockID")?;
            if let Some(av) = av {
                let view = av.current(block, "")?;
                json!({"filters":rows(&view["filters"]),"sorts":rows(&view["sorts"])})
            } else {
                json!({"filters":null,"sorts":null})
            }
        }
        "getAttributeViewFieldViews" => {
            let field = required_string(v, "keyID")?;
            if !valid(key) || !valid(field) {
                return Err(INVALID_ID);
            }
            field_views(av.as_ref().ok_or(UNAVAILABLE)?, field)?
        }
        "getAttributeViewPrimaryKeyValues" => primary(db, av.as_ref().ok_or(UNAVAILABLE)?, v)?,
        "getAttributeViewItemStatuses" => search::statuses(av.as_ref(), v)?,
        "getAttributeView" => {
            let mut out = json!({"av":null});
            if let Some(data) = av {
                out["av"] = data.doc
            }
            out
        }
        _ => unreachable!(),
    };
    checked(result)
}

/// A custom-avs attribute alone does not establish a binding. Check that
/// the matching source is still a non-detached primary row in this scope.
pub(super) fn backlink_databases(
    db: &Connection,
    origin: &str,
    mut owners: std::collections::BTreeMap<String, std::collections::BTreeSet<String>>,
    selected: Option<&str>,
) -> Result<Value> {
    if let Some(chosen) = selected {
        owners.entry(chosen.into()).or_default();
    }
    if owners.is_empty() {
        return Ok(json!([]));
    }
    let book = super::paths::notebook(db, origin)?;
    let workspace: i64 =
        db.query_row("SELECT workspace FROM books WHERE id=?", [book.row], |r| {
            r.get(0)
        })?;
    let catalog = Catalog::read(db)?;
    let mut result = vec![];
    let mut budget = 64usize << 20;
    let mut remaining = MAX;
    for (key, blocks) in owners {
        if !catalog
            .entries
            .get(&key)
            .is_some_and(|c| c.iter().all(|b| b.workspace == workspace))
        {
            continue;
        }
        let Some(view) = catalog.visible(db, &key, &mut budget)? else {
            continue;
        };
        if selected != Some(&key)
            && !rows(&view.primary()?["values"]).iter().any(|cell| {
                cell["isDetached"] != true && blocks.contains(text(&cell["block"]["id"]))
            })
        {
            continue;
        }
        let fields = view.fields().iter().map(|f| &f["key"]).collect::<Vec<_>>();
        let result_item = json!({"id":key,"name":view.name(),"keys":fields});
        remaining = remaining
            .checked_sub(result_item.to_string().len())
            .ok_or(LIMIT)?;
        result.push(result_item);
    }
    result.sort_by(|a, b| text(&a["name"]).cmp(text(&b["name"])));
    Ok(Value::Array(result))
}

/// Batch deletion checks share a single carrier scan and resource budget.
pub(super) fn surviving_carrier(
    db: &Connection,
    bindings: &std::collections::HashSet<(String, String)>,
    deleted: &std::collections::HashSet<String>,
    whole: &std::collections::HashSet<i64>,
) -> Result<bool> {
    if bindings.is_empty() {
        return Ok(false);
    }
    let catalog = Catalog::read(db)?;
    let mut budget = 64usize << 20;
    let mut scope = db.prepare_cached(
        "SELECT 1 FROM books source JOIN books dest ON source.workspace=dest.workspace
         WHERE source.source_path=? AND dest.source_path=?",
    )?;
    for (key, folder) in bindings {
        let Some(av) = catalog.get(db, key, &mut budget)? else {
            continue;
        };
        for carrier in av.carriers {
            if !deleted.contains(&carrier.id)
                && scope.exists((folder, &carrier.book))?
                && let Some((row, _)) = super::paths::find(db, &carrier.id, None)?
                && !whole.contains(&row)
            {
                return Ok(true);
            }
        }
    }
    Ok(false)
}
