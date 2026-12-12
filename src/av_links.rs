//! Load each linked AV once per view. A rollup's conditions are evaluated on
//! the linked records, independently of view filters and relation candidates.
use super::{Store, array, filter, has_filters, text};
use crate::Result;
use rusqlite::params;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Default)]
struct Requested<'a> {
    relations: Vec<&'a Value>,
    rollups: Vec<&'a Value>,
}

#[derive(Default)]
pub(super) struct Links {
    pub(super) editable: HashSet<String>,
    labels: HashMap<String, HashMap<String, String>>,
    matches: HashMap<String, HashSet<String>>,
}

impl Links {
    pub(super) fn label<'a>(&'a self, target: &str, id: &'a str) -> &'a str {
        self.labels
            .get(target)
            .and_then(|rows| rows.get(id))
            .map(String::as_str)
            .unwrap_or(id)
    }

    pub(super) fn count(&self, key: &Value, relation: Option<&Value>) -> String {
        let ids = relation
            .map(|v| array(&v["relation"]["blockIDs"]))
            .unwrap_or_default();
        if !has_filters(&key["rollup"]) {
            return ids.len().to_string();
        }
        // Showing the unfiltered total when the target or rule is not
        // available would present a plausibly correct but misleading value.
        let Some(matched) = self.matches.get(text(&key["id"])) else {
            return "无法计算".into();
        };
        ids.iter()
            .filter(|id| matched.contains(text(id)))
            .count()
            .to_string()
    }
}

impl Store {
    // An AV identifier may point to shared storage or notebook storage. Never
    // pick an arbitrary copy, or treat an attachment as an editable database.
    pub(super) fn linked_file(&self, workspace: i64, target: &str) -> Result<Option<i64>> {
        if target.is_empty()
            || !target
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
        {
            return Ok(None);
        }
        let mut query = self.0.prepare_cached(
            "SELECT id FROM resources WHERE workspace=?1 AND path IN
                (SELECT ?2 UNION ALL SELECT source_path||'/'||?2 FROM books WHERE workspace=?1)
                LIMIT 2",
        )?;
        let mut files = query.query(params![workspace, format!("storage/av/{target}.json")])?;
        let Some(row) = files.next()? else {
            return Ok(None);
        };
        let file = row.get(0)?;
        Ok(files.next()?.is_none().then_some(file))
    }

    pub(super) fn view_links(
        &self,
        workspace: i64,
        source: i64,
        doc: &Value,
        columns: &[&Value],
    ) -> Result<Links> {
        let relations: HashMap<_, _> = array(&doc["keyValues"])
            .iter()
            .map(|field| &field["key"])
            .filter(|key| key["type"] == "relation")
            .map(|key| (text(&key["id"]), text(&key["relation"]["avID"])))
            .collect();
        // A hidden relation may still supply a visible Count all column.
        let mut targets: BTreeMap<&str, Requested> = BTreeMap::new();
        for column in columns {
            let key = &column["key"];
            let rollup = &key["rollup"];
            if key["type"] == "relation" {
                let target = text(&key["relation"]["avID"]);
                targets.entry(target).or_default().relations.push(key);
            } else if key["type"] == "rollup"
                && rollup["calc"]["operator"] == "Count all"
                && has_filters(rollup)
                && let Some(target) = relations.get(text(&rollup["relationKeyID"]))
            {
                targets.entry(target).or_default().rollups.push(key);
            }
        }
        let mut links = Links::default();
        if targets.is_empty() {
            return Ok(links);
        }
        let mut remaining = 1_000_000usize;
        for (target, requested) in targets {
            let Some(file) = self.linked_file(workspace, target)? else {
                continue;
            };
            let loaded;
            let linked = if file == source {
                doc
            } else {
                loaded = match self.av(file) {
                    Ok((_, _, linked)) => linked,
                    Err(crate::Error::Invalid(_)) => continue,
                    Err(e) => return Err(e),
                };
                &loaded
            };
            if linked["id"] != target {
                continue;
            }
            for key in &requested.relations {
                if super::relations::check_pair(doc, key, linked).is_ok() {
                    links.editable.insert(text(&key["id"]).to_owned());
                }
            }
            let mut rows = 0;
            let mut labels = HashMap::new();
            for field in array(&linked["keyValues"])
                .iter()
                .filter(|f| f["key"]["type"] == "block")
            {
                rows += array(&field["values"]).len();
                if requested.relations.is_empty() {
                    continue;
                }
                for entry in array(&field["values"]) {
                    labels.insert(
                        text(&entry["blockID"]).into(),
                        text(&entry["block"]["content"]).into(),
                    );
                }
            }
            // Bound the total number of target rows evaluated across rollups.
            for key in requested.rollups {
                let Some(left) = remaining.checked_sub(rows.max(1)) else {
                    continue;
                };
                remaining = left;
                if let Ok(matched) = filter::evaluate(linked, &key["rollup"]) {
                    links.matches.insert(text(&key["id"]).to_owned(), matched);
                }
            }
            links.labels.insert(target.to_owned(), labels);
        }
        Ok(links)
    }
}
