//! Explicit preview only. Never index the results or run nested embed scripts.
use super::{SIZE, execute};
use crate::{
    Result,
    api::{
        Document, bad_type,
        children::{container, filtered_content, kind},
        escape, load, navigation, optional_bool,
        order::{Position, children, heading_range, id, is_block, locate},
        page, required, required_string, string_array, valid,
    },
    block_dom,
};
use regex::Regex;
use rusqlite::{Connection, OptionalExtension};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

fn visible<'a>(pos: Position<'a>, mode: i64) -> Vec<&'a Value> {
    let node = pos.node();
    let mut nodes = vec![];
    match kind(node) {
        "NodeDocument" => nodes.extend(children(node)),
        "NodeHeading" => {
            if mode != 2 {
                nodes.push(node)
            }
            if mode != 1 && node["Properties"]["fold"] != "1" {
                nodes.extend(heading_range(pos))
            }
        }
        _ => nodes.push(node),
    }
    let mut folds = block_dom::Folds::default();
    nodes
        .retain(|n| is_block(n) && kind(n) != "NodeKramdownBlockIAL" && folds.advance(n).is_none());
    nodes
}

fn preview(
    db: &Connection,
    doc: &Document,
    key: &str,
    mode: i64,
    crumb: bool,
    direct: bool,
    counts: &HashMap<String, usize>,
) -> Result<Option<Value>> {
    let mut route = vec![];
    if !locate(std::slice::from_ref(&doc.root), key, &mut route) {
        return Ok(None);
    }
    let Some(pos) = route.last().copied() else {
        return Ok(None);
    };
    let node = pos.node();
    let root = id(&doc.root);
    if !is_block(node)
        || matches!(kind(node), "NodeBlockQueryEmbed" | "NodeKramdownBlockIAL")
        || root == doc.book
    {
        return Ok(None);
    }
    let nodes = visible(pos, mode);
    let dom = block_dom::render_page(&nodes, 1, counts, None, None)?;
    let mut markdown = String::new();
    for node in nodes {
        filtered_content(node, &mut markdown, &[], false)
    }
    let hpath = format!("{}{}", doc.book_name, doc.path(db, true)?);
    let mut paths = json!([]);
    if crumb {
        paths = navigation::breadcrumb(db, doc, &route, &[])?;
        if let Some(items) = paths.as_array_mut() {
            if let Some(first) = items.first_mut() {
                first["name"] = json!(escape(&hpath));
                first["documentTitle"] = json!(escape(&doc.title));
            }
            if let Some(item) = items.last_mut()
                && item["type"] != "NodeDocument"
            {
                item["name"] = if mode == 2 && kind(node) == "NodeHeading" {
                    json!(navigation::label(node, &[], true)?)
                } else {
                    json!("")
                };
            }
        }
    }
    let block = json!({
    "box":doc.book,"path":doc.path(db,false)?,"hPath":hpath,"id":key,"rootID":root,"parentID":"",
    "name":"","alias":"","memo":"","tag":"","content":dom,"fcontent":"","markdown":markdown,
    "folded":false,"type":kind(node),"subType":"","refText":"","refs":null,"defID":"","defPath":"",
    "ial":node["Properties"],"children":null,"depth":0,"count":0,"refCount":0,"sort":0,
    "created":"","updated":"","riffCardID":"","riffCard":null
    });
    Ok(Some(
        json!({"block":block,"blockPaths":paths,"allowChildOperation":direct&&container(node)}),
    ))
}

fn exclusions(v: &Value) -> Result<HashSet<&str>> {
    let ids = required(v, "excludeIDs")?;
    let rows = ids
        .as_array()
        .ok_or_else(|| bad_type("excludeIDs", ids, "[]json.RawMessage"))?;
    if rows.len() > 500 {
        return Err(SIZE);
    }
    if rows.iter().any(|x| !x.is_string() && !x.is_null()) {
        string_array(v, "excludeIDs", true)?;
    }
    Ok(rows.iter().filter_map(Value::as_str).collect())
}
pub(in crate::api) fn query(db: &Connection, path: &str, v: &Value) -> Result<Value> {
    required_string(v, "embedBlockID")?;
    let mode = if v["headingMode"].is_null() {
        0
    } else {
        v["headingMode"]
            .as_f64()
            .ok_or_else(|| bad_type("headingMode", &v["headingMode"], "float64"))? as i64
    };
    let crumb = optional_bool(v, "breadcrumb")?;
    let mut keys = Vec::new();
    let mut direct = None;
    if path == "/api/search/getEmbedBlock" {
        let mut seen = HashSet::new();
        for key in string_array(v, "includeIDs", true)? {
            if valid(key) && seen.insert(key) {
                keys.push(key.to_owned())
            }
        }
    } else {
        let stmt = required_string(v, "stmt")?;
        let excluded = exclusions(v)?;
        let result = execute(db, stmt, true)?;
        static SINGLE: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(
                r"(?i)^\s*select\s+\*\s+from\s+blocks\s+where\s+\(*\s*(?:\w+\.)?id\s*=\s*'([0-9]{14}-[a-z0-9]{7})'\s*\)*\s*;?\s*$",
            )
            .unwrap()
        });
        direct = SINGLE
            .captures(stmt)
            .and_then(|m| m.get(1))
            .map(|m| m.as_str());
        for row in result.data {
            // Native block projection requires a complete block row. Scalar and
            // partial selects are useful for query/sql but cannot name embed targets.
            if row.as_object().is_none_or(|o| o.len() != 21)
                || ["id", "box", "type", "root_id", "path", "ial", "markdown"]
                    .iter()
                    .any(|k| !row[k].is_string())
                || row["type"] == "query_embed"
            {
                continue;
            }
            if let Some(key) = row["id"]
                .as_str()
                .filter(|id| valid(id) && !excluded.contains(id))
            {
                keys.push(key.to_owned())
            }
        }
    }
    // A single tree at a time even for a broad query. Bound the total cost of
    // reloading alternating roots as well as the final serialized result.
    let mut bytes = 8usize << 20;
    let mut source = 32usize << 20;
    let mut out = vec![];
    let mut current = None::<(i64, Document, HashMap<String, usize>)>;
    let mut q = db.prepare(
        "SELECT n.id,length(CAST(n.structure AS BLOB)) FROM source_blocks s
 JOIN notes n ON n.id=s.note JOIN books b ON b.id=n.book
 LEFT JOIN resources r ON r.workspace=b.workspace AND r.path=b.source_path||'/.siyuan/conf.json'
 WHERE s.block=? AND n.trash=0 AND n.structure IS NOT NULL
 AND coalesce(json_extract(CAST(coalesce(r.edited,r.data) AS TEXT),'$.closed'),0)=0
 AND coalesce(json_extract(CAST(coalesce(r.edited,r.data) AS TEXT),'$.encrypted'),0)=0",
    )?;
    let deadline = Instant::now() + Duration::from_secs(3);
    for key in &keys {
        if Instant::now() > deadline {
            return Err(SIZE);
        }
        let Some((note, len)) = q
            .query_row([key], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, usize>(1)?)))
            .optional()?
        else {
            continue;
        };
        if current.as_ref().is_none_or(|(n, _, _)| *n != note) {
            if len > 2 << 20 {
                return Err(SIZE);
            }
            source = source.checked_sub(len).ok_or(SIZE)?;
            let Some(doc) = load(db, key)? else { continue };
            let counts = page::ref_counts(db, id(&doc.root))?;
            current = Some((note, doc, counts));
        }
        let (_, doc, counts) = current.as_ref().ok_or(SIZE)?;
        if let Some(item) = preview(db, doc, key, mode, crumb, direct == Some(key), counts)? {
            bytes = bytes.checked_sub(item.to_string().len()).ok_or(SIZE)?;
            out.push(item)
        }
    }
    Ok(json!({"blocks":out}))
}
