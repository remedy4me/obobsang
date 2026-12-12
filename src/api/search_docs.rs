//! searchDocs uses the live ancestor titles and document IAL, not body FTS.
//! Match the default kernel settings (case-insensitive, 64 documents).
use super::{notebooks, optional_bool, paths, required_string, string_array, valid};
use crate::{Error, Result, attributes::decode};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::{cmp::Reverse, collections::BTreeMap};

pub(super) fn query(db: &Connection, body: &Value) -> Result<Value> {
    let keyword = required_string(body, "k")?.trim();
    let exact_id = valid(keyword);
    if optional_bool(body, "flashcard")? {
        return Err(Error::Invalid("暂不支持闪卡计数"));
    }
    let exclude = string_array(body, "excludeIDs", false)?
        .into_iter()
        .map(str::to_ascii_lowercase)
        .collect::<Vec<_>>();
    let lower = keyword.to_lowercase();
    let terms = lower.split_whitespace().collect::<Vec<_>>();
    if terms.len() > 256 || keyword.len() > 16384 {
        return Err(Error::Invalid("搜索条件过长"));
    }
    let mut results = Vec::new();
    let mut candidates = BTreeMap::new();
    let mut cache = paths::Cache::default();
    let mut read = db.prepare_cached(
        "SELECT id,title,json_extract(ltrim(structure,char(65279)),
        '$.Properties.name','$.Properties.alias','$.Properties.memo') FROM notes
        WHERE book=?1 AND trash=0 AND structure IS NOT NULL AND (?2 IS NULL OR id=?2)",
    )?;
    let mut count = 0;
    for conf in notebooks(db, &json!({}))?["notebooks"]
        .as_array()
        .ok_or_else(paths::unavailable)?
    {
        let id = conf["id"].as_str().ok_or_else(paths::unavailable)?;
        if conf["closed"] == true || !valid(id) {
            continue;
        }
        let book = paths::notebook(db, id)?;
        let name = book.name.to_lowercase();
        if !exact_id && (terms.is_empty() || terms.iter().any(|term| name.contains(term))) {
            results.push((name!=lower,json!({"box":id,"boxIcon":conf["icon"],"path":"/","hPath":format!("{}/",book.name),"title":book.name})));
        }
        if terms.is_empty() {
            continue;
        }
        let only = if exact_id {
            let Some((key, _)) = paths::find(db, keyword, Some(book.row))? else {
                continue;
            };
            Some(key)
        } else {
            None
        };
        let mut rows = read.query((book.row, only))?;
        while let Some(row) = rows.next()? {
            count += 1;
            if count > 100_000 {
                return Err(Error::Invalid("待检索文档数量过多"));
            }
            let key: i64 = row.get(0)?;
            let chain = cache.chain(db, &book, key)?;
            if chain.last().is_some_and(|m| m.id == id) {
                continue;
            }
            let path = paths::physical(&chain);
            if !exact_id && exclude.iter().any(|s| path.contains(s)) {
                continue;
            }
            let title: String = row.get(1)?;
            let raw: String = row.get(2)?;
            let attrs: Value = serde_json::from_str(&raw).map_err(|_| paths::unavailable())?;
            let [name, alias, memo] =
                [0, 1, 2].map(|i| decode(attrs[i].as_str().unwrap_or_default()));
            let human = paths::human(&chain);
            let folded = [&human, &name, &alias, &memo].map(|s| s.to_lowercase());
            if !exact_id
                && !terms
                    .iter()
                    .all(|term| folded.iter().any(|s| s.contains(term)))
            {
                continue;
            }
            let exact = title.to_lowercase() == lower
                || folded[1] == lower
                || folded[2].split(',').any(|a| a == lower);
            // Native SQL limits by exactness, notebook descending and depth
            // before the final hPath sort. Keep only the leading candidates.
            let rank = (!exact, Reverse(id.to_owned()), chain.len(), key);
            candidates.insert(
                rank,
                (
                    !exact,
                    json!({"box":id,"boxIcon":conf["icon"],"title":title,
                "hPath":format!("{}{human}",book.name),"name":name,"alias":alias,"path":path}),
                ),
            );
            if candidates.len() > 64 {
                candidates.pop_last();
            }
        }
    }
    results.extend(candidates.into_values());
    results.sort_by(|(a, x), (b, y)| {
        a.cmp(b)
            .then_with(|| x["hPath"].as_str().cmp(&y["hPath"].as_str()))
    });
    Ok(Value::Array(results.into_iter().map(|(_, v)| v).collect()))
}
