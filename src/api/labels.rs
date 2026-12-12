//! Saved reference text and named blocks in local, unencrypted notebooks.
//! This follows the default SQLite LIKE behavior (ASCII case-insensitive,
//! literal wildcards). Attribute-view relations and embeds are not expanded.
//! A notebook hint does not restrict plain notebooks. Only native IDs are
//! returned. Empty anchors yield no definitions. This prevents a match for every
//! unnamed block. The title limit follows SiYuan. Both pending targets and
//! results have a separate 4096-ID safety bound and fail instead of truncating.
use super::{
    order::{children, id, is_block},
    valid,
};
use crate::{Error, Result, attributes, rich_title};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashSet};

const MAX_IDS: usize = 4096;
const TITLE_LIMIT: usize = 32;
const INVALID_TREE: Error = Error::Invalid("文档结构无效");

#[derive(Default)]
struct Matches {
    direct: BTreeSet<String>,
    targets: BTreeSet<String>,
    titles: usize,
}

fn record(set: &mut BTreeSet<String>, key: &str) -> Result<()> {
    if valid(key) {
        set.insert(key.to_owned());
        if set.len() > MAX_IDS {
            return Err(Error::Invalid("匹配块数量过多"));
        }
    }
    Ok(())
}

fn named(node: &Value, anchor: &str) -> bool {
    let props = &node["Properties"];
    props["name"]
        .as_str()
        .is_some_and(|s| attributes::decode(s).eq_ignore_ascii_case(anchor))
        || props["alias"].as_str().is_some_and(|s| {
            attributes::decode(s)
                .split(',')
                .any(|alias| alias.eq_ignore_ascii_case(anchor))
        })
}

fn reference(node: &Value) -> Option<&str> {
    let mark = node["Type"] == "NodeTextMark"
        && node["TextMarkType"]
            .as_str()
            .is_some_and(|s| s.split_whitespace().any(|t| t == "block-ref"));
    if mark || node["Type"] == "NodeBlockRef" {
        node["TextMarkBlockRefID"].as_str().filter(|key| valid(key))
    } else {
        None
    }
}

impl Matches {
    // SiYuan indexes only the first occurrence of a target within one
    // source block. Inline containers share the enclosing block's seen set.
    fn visit<'a>(
        &mut self,
        node: &'a Value,
        anchor: &str,
        seen: &mut HashSet<&'a str>,
    ) -> Result<()> {
        if is_block(node) && !id(node).is_empty() {
            if named(node, anchor) {
                record(&mut self.direct, id(node))?;
            }
            if node["Type"] == "NodeCustomBlock" {
                return Ok(());
            }
            let mut block_refs = HashSet::new();
            for child in children(node) {
                self.visit(child, anchor, &mut block_refs)?;
            }
        } else {
            if let Some(target) = reference(node)
                && seen.insert(target)
                && node["TextMarkTextContent"]
                    .as_str()
                    .is_some_and(|s| s.eq_ignore_ascii_case(anchor))
            {
                record(&mut self.targets, target)?;
            }
            for child in children(node) {
                self.visit(child, anchor, seen)?;
            }
        }
        Ok(())
    }

    fn document(&mut self, root: &Value, title: &str, anchor: &str) -> Result<()> {
        // notes.title contains the current rich title projection. The plain
        // Properties.title in an imported file may only be a stale cache.
        if self.titles < TITLE_LIMIT
            && title
                .replace('\u{200b}', "")
                .replace("\u{200d}#", "#")
                .eq_ignore_ascii_case(anchor)
        {
            record(&mut self.direct, id(root))?;
            self.titles += 1;
        }
        if root.get("DocumentTitle").is_some()
            && let Some(rich) = rich_title::read(root)?
        {
            let mut seen = HashSet::new();
            for node in &rich.nodes {
                self.visit(node, anchor, &mut seen)?;
            }
        }
        self.visit(root, anchor, &mut HashSet::new())
    }
}

fn tree(row: &rusqlite::Row<'_>) -> Result<Value> {
    let raw = row.get_ref(0)?.as_str().map_err(|_| INVALID_TREE)?;
    serde_json::from_str(raw.trim_start_matches('\u{feff}')).map_err(|_| INVALID_TREE)
}

fn resolve(node: &Value, hits: &mut Matches) -> Result<()> {
    if is_block(node) && hits.targets.remove(id(node)) {
        record(&mut hits.direct, id(node))?;
    }
    if node["Type"] != "NodeCustomBlock" && !hits.targets.is_empty() {
        for child in children(node) {
            resolve(child, hits)?;
        }
    }
    Ok(())
}

pub(super) fn query(db: &Connection, body: &Value) -> Result<Value> {
    let anchor = body
        .get("anchor")
        .ok_or(Error::Invalid("Field [anchor] is required"))?
        .as_str()
        .ok_or(Error::Invalid("Field [anchor] should be of type [String]"))?;
    if anchor.is_empty() {
        return Ok(json!({"refDefs":[]}));
    }
    let mut hits = Matches::default();
    // There is no name/alias index. Scan those keys without parsing every
    // tree. Include escaped JSON keys and stream one live document at a time.
    let mut select = db.prepare_cached(
        r#"SELECT n.structure,n.title FROM notes n NOT INDEXED
        WHERE n.trash=0 AND n.structure IS NOT NULL AND (
          n.title=?1 COLLATE NOCASE OR instr(n.title,char(8203)) OR instr(n.title,char(8205))
          OR EXISTS(SELECT 1 FROM source_refs r WHERE r.note=n.id)
          OR instr(n.structure,'"name"') OR instr(n.structure,'"alias"') OR instr(n.structure,'\u')
        ) ORDER BY n.id"#,
    )?;
    let mut rows = select.query([anchor])?;
    while let Some(row) = rows.next()? {
        let title = row.get_ref(1)?.as_str().map_err(|_| INVALID_TREE)?;
        hits.document(&tree(row)?, title, anchor)?;
    }
    // The ID index also contains some non-block IDs (e.g. table rows).
    // Check target types once per matching live document, never per reference.
    if !hits.targets.is_empty() {
        let keys = serde_json::to_string(&hits.targets).map_err(|_| INVALID_TREE)?;
        let mut targets = db.prepare_cached(
            "SELECT n.structure FROM notes n WHERE n.trash=0 AND n.id IN (
            SELECT s.note FROM json_each(?1) j CROSS JOIN source_blocks s WHERE s.block=j.value
        )",
        )?;
        let mut rows = targets.query([keys])?;
        while let Some(row) = rows.next()? {
            resolve(&tree(row)?, &mut hits)?;
        }
    }
    let defs: Vec<_> = hits
        .direct
        .into_iter()
        .rev()
        .map(|key| json!({"refID":key,"defIDs":[]}))
        .collect();
    Ok(json!({"refDefs":defs}))
}
