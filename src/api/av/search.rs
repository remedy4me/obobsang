use super::{
    Catalog, Database, LIMIT, UNAVAILABLE, UNSUPPORTED, field, optional_bool, required_string,
    rows, string_array, text,
};
use crate::Result;
use rusqlite::Connection;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

// smetrics.JaroWinkler(name, keyword, 0.7, 4) on the original UTF-8 bytes.
pub(in crate::api) fn similarity(a: &str, b: &str) -> f64 {
    if a == b {
        return 1.0;
    }
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let range = (a.len().max(b.len()) / 2).saturating_sub(1);
    let mut used = vec![false; b.len()];
    let mut matched = Vec::new();
    for (i, c) in a.iter().enumerate() {
        if let Some(j) = (i.saturating_sub(range)..(i + range + 1).min(b.len()))
            .find(|&j| !used[j] && b[j] == *c)
        {
            used[j] = true;
            matched.push(*c);
        }
    }
    if matched.is_empty() {
        return 0.0;
    }
    let n = matched.len() as f64;
    let diff = matched
        .iter()
        .zip(b.iter().zip(used).filter_map(|(c, p)| p.then_some(c)))
        .filter(|(l, r)| l != r)
        .count();
    let score = (n / a.len() as f64 + n / b.len() as f64 + 1.0 - (diff / 2) as f64 / n) / 3.0;
    if score <= 0.7 {
        return score;
    }
    let prefix = a.iter().zip(b).take(4).take_while(|(x, y)| x == y).count();
    score + 0.1 * (prefix as f64) * (1.0 - score)
}

fn score(name: &str, words: &[&str]) -> Result<Option<f64>> {
    if name.len() > 4096 {
        return Err(LIMIT);
    }
    if words.is_empty() {
        return Ok(None);
    }
    let lower = name.to_lowercase();
    let mut result = 0.0;
    for word in words {
        if !lower.contains(&word.to_lowercase()) {
            return Ok(None);
        }
        result += similarity(name, word);
    }
    Ok(Some(result))
}

pub(super) fn by_name(db: &Connection, v: &Value) -> Result<Value> {
    let query = required_string(v, "keyword")?;
    let views = optional_bool(v, "includeViewMatches")?;
    let excluded = string_array(v, "excludes", false)?;
    let words = query.split_whitespace().collect::<Vec<_>>();
    if query.len() > 1024 || words.len() > 32 {
        return Err(LIMIT);
    }
    let catalog = Catalog::read(db)?;
    let block = field(v, "blockID")?;
    let current = field(v, "avID")?;
    let scope = if !block.is_empty() {
        db.prepare_cached(
            "SELECT b.workspace FROM source_blocks s JOIN notes n ON s.note=n.id
             JOIN books b ON b.id=n.book WHERE s.block=? AND n.trash=0 LIMIT 2",
        )?
        .query_map([block], |r| r.get::<_, i64>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?
    } else if !current.is_empty() {
        catalog
            .entries
            .get(current)
            .into_iter()
            .flatten()
            .map(|c| c.workspace)
            .collect::<HashSet<_>>()
            .into_iter()
            .collect()
    } else {
        vec![]
    };
    if (!block.is_empty() || !current.is_empty()) && scope.len() != 1 {
        return Err(UNAVAILABLE);
    }
    if !current.is_empty()
        && !catalog
            .entries
            .get(current)
            .is_some_and(|list| list.iter().all(|c| Some(&c.workspace) == scope.first()))
    {
        return Err(UNAVAILABLE);
    }
    let mut results = vec![];
    let mut budget = 64usize << 20;
    for (id, carriers) in &catalog.entries {
        if excluded.contains(&id.as_str())
            || scope.first().is_some_and(|w| *w != carriers[0].workspace)
        {
            continue;
        }
        let Some(data) = catalog.visible(db, id, &mut budget)? else {
            continue;
        };
        let name = text(&data.doc["name"]);
        let parent = score(name, &words)?;
        let mut best = parent;
        let mut matches = vec![];
        if views {
            for view in data.views() {
                let rank = score(text(&view["name"]), &words)?;
                if rank.is_some() {
                    matches.push(text(&view["id"]))
                }
                if rank > best {
                    best = rank
                }
            }
        }
        if best.is_none() && !words.is_empty() {
            continue;
        }
        let carrier = &carriers[0];
        let hpath = carrier.path(db)?;
        if (hpath.len() + name.len() + 256).saturating_mul(data.views().len() + 1) > 1 << 20 {
            return Err(LIMIT);
        }
        let mut item = json!({"avID":id,"avName":name,"viewName":"","viewID":"","viewLayout":"","blockID":carrier.id,"hPath":hpath});
        let mut children = vec![];
        for view in data.views() {
            let mut child = item.clone();
            child["viewID"] = view["id"].clone();
            child["viewName"] = view["name"].clone();
            child["viewLayout"] = view["type"].clone();
            if matches.contains(&text(&view["id"])) {
                child["matched"] = true.into()
            }
            children.push(child)
        }
        if parent.is_some() {
            item["matched"] = true.into()
        }
        if !children.is_empty() {
            item["children"] = Value::Array(children)
        }
        if item.to_string().len() > 1 << 20 {
            return Err(LIMIT);
        }
        results.push((best.unwrap_or_default(), data.revision, item));
        results.sort_by(|a, b| b.0.total_cmp(&a.0).then(b.1.cmp(&a.1)));
        results.truncate(12);
    }
    Ok(json!({"results":results.into_iter().map(|r|r.2).collect::<Vec<_>>() }))
}

pub(super) fn content(value: &Value) -> String {
    let kind = text(&value["type"]);
    match kind {
        "number" | "date" | "created" | "updated" => {
            text(&value[kind]["formattedContent"]).to_owned()
        }
        "select" | "mSelect" => rows(&value["mSelect"])
            .iter()
            .map(|c| text(&c["content"]))
            .collect::<Vec<_>>()
            .join(" "),
        "mAsset" => rows(&value[kind])
            .iter()
            .map(|a| format!("{} {}", text(&a["name"]), text(&a["content"])))
            .collect::<Vec<_>>()
            .join(" "),
        "checkbox" => if value["checkbox"]["checked"] == true {
            "√"
        } else {
            ""
        }
        .into(),
        _ => text(&value[kind]["content"]).trim().to_owned(),
    }
}

pub(super) fn order<'a>(av: &'a Database, view: &'a Value) -> Result<Vec<&'a str>> {
    let mut seen = HashSet::new();
    let primary = rows(&av.primary()?["values"])
        .iter()
        .map(|v| text(&v["blockID"]));
    Ok(rows(&view["itemIds"])
        .iter()
        .map(text)
        .chain(primary)
        .filter(|s| seen.insert(*s))
        .collect())
}

pub(super) fn statuses(av: Option<&Database>, v: &Value) -> Result<Value> {
    let requested = string_array(v, "itemIDs", true)?;
    let av = av.ok_or(UNAVAILABLE)?;
    let view = av.current(text(&v["blockID"]), text(&v["viewID"]))?;
    let query = text(&v["query"]).to_lowercase();
    let words = query.split_whitespace().collect::<Vec<_>>();
    if words.len() > 64 || query.len() > 4096 {
        return Err(LIMIT);
    }
    let ids = order(av, view)?;
    let (visible, groups) = crate::av::api_members(&av.doc, view, &ids)?;
    let grouped = groups.is_some();
    let mut active = HashSet::new();
    if let Some(grouping) = groups {
        for group in grouping.groups.into_iter().filter(|g| !g.hidden) {
            active.extend(group.rows)
        }
    }
    let mut matched = HashSet::new();
    if !words.is_empty() {
        for cell in av.fields().iter().flat_map(|kv| rows(&kv["values"])) {
            let data = content(cell).to_lowercase();
            if words.iter().all(|w| data.contains(w)) {
                matched.insert(text(&cell["blockID"]));
            }
        }
    }
    let primary = rows(&av.primary()?["values"])
        .iter()
        .map(|c| text(&c["blockID"]))
        .collect::<HashSet<_>>();
    let mut out = json!({});
    for id in requested.into_iter().filter(|id| !id.is_empty()) {
        out[id] = if !primary.contains(id) {
            "itemNotFound"
        } else if (!words.is_empty() && !matched.contains(id)) || !visible.contains(id) {
            "filtered"
        } else if grouped && !active.contains(id) {
            "groupHidden"
        } else {
            "visible"
        }
        .into();
    }
    Ok(out)
}

pub(super) fn target(db: &Connection, v: &Value) -> Result<Value> {
    let block = text(&v["id"]);
    let mut seen = HashSet::new();
    let terms = rows(&v["keywords"])
        .iter()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|k| !k.is_empty() && seen.insert(*k))
        .collect::<Vec<_>>();
    if block.is_empty() || terms.is_empty() {
        return Ok(Value::Null);
    }
    if terms.len() > 64 || terms.iter().map(|k| k.len()).sum::<usize>() > 4096 {
        return Err(LIMIT);
    }
    let catalog = Catalog::read(db)?;
    let Some(id) = catalog.locate(block)? else {
        return Ok(Value::Null);
    };
    let Some(av) = catalog.get(db, id, &mut (64 << 20))? else {
        return Ok(Value::Null);
    };
    let view = av.current(block, "")?;
    let mut matches = HashMap::new();
    for kv in av.fields() {
        for cell in rows(&kv["values"]) {
            let value = content(cell);
            if terms.iter().any(|k| value.contains(k)) {
                matches
                    .entry(text(&cell["blockID"]))
                    .or_insert((&kv["key"]["id"], &cell["id"]));
            }
        }
    }
    if matches.is_empty() {
        return Ok(Value::Null);
    }
    if matches.len() > 1 && !rows(&view["sorts"]).is_empty() {
        return Err(UNSUPPORTED);
    }
    let primary = rows(&av.primary()?["values"]);
    let ids = order(&av, view)?;
    let (mask, groups) = crate::av::api_members(&av.doc, view, &ids)?;
    let mut ordered = vec![];
    if let Some(groups) = groups.as_ref() {
        for hidden in [false, true] {
            for group in &groups.groups {
                if group.hidden == hidden {
                    ordered.extend(group.rows.iter().map(|id| (id.as_str(), group.id.as_str())))
                }
            }
        }
    } else {
        ordered.extend(
            ids.iter()
                .filter(|id| mask.contains(**id))
                .map(|id| (*id, "")),
        )
    }
    ordered.extend(primary.iter().map(|c| (text(&c["blockID"]), "")));
    let carrier = av
        .carriers
        .iter()
        .find(|c| c.id == block)
        .ok_or(UNAVAILABLE)?;
    for (item, group) in ordered {
        let Some((key, value)) = matches.get(item) else {
            continue;
        };
        let Some(row) = primary.iter().find(|c| c["blockID"] == item) else {
            continue;
        };
        let mut result = json!({"avID":id,"databaseBlockID":block,"notebookID":carrier.book,
            "viewID":view["id"],"itemID":item,"valueID":row["id"],"matchedValueID":value,
            "matchedKeyID":key,"title":content(row),"boundBlockID":row["block"]["id"],
            "isDetached":row["isDetached"]==true,"keywords":terms});
        if !group.is_empty() {
            result["groupID"] = group.into()
        }
        return Ok(result);
    }
    Ok(Value::Null)
}
