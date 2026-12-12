//! Load each linked AV once per view. A rollup's conditions are evaluated on
//! the linked records, independently of view filters and relation candidates.
use super::{Store, array, has_filters, rollup, text};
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
    outputs: HashMap<String, rollup::Output>,
    invalid: HashSet<String>,
}

impl Links {
    pub(super) fn label<'a>(&'a self, target: &str, id: &'a str) -> &'a str {
        self.exact_label(target, id).unwrap_or(id)
    }

    pub(super) fn exact_label(&self, target: &str, id: &str) -> Option<&str> {
        self.labels.get(target)?.get(id).map(String::as_str)
    }

    pub(super) fn settings(&mut self, id: &str) -> Option<super::RollupSettings> {
        self.outputs.get_mut(id)?.settings.take()
    }

    pub(super) fn rollup(&self, key: &Value, row: &str, relation: Option<&Value>) -> String {
        let id = text(&key["id"]);
        if let Some(out) = self.outputs.get(id) {
            return out.get(row).into();
        }
        // Legacy views can count raw links without a resolved destination.
        // Do not fall back to this approximation for a filtered or broken rule.
        if key["rollup"]["calc"]["operator"] == "Count all"
            && !has_filters(&key["rollup"])
            && !self.invalid.contains(id)
        {
            return relation
                .map_or(0, |v| array(&v["relation"]["blockIDs"]).len())
                .to_string();
        }
        "无法计算".into()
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
                (SELECT ?2 UNION ALL SELECT source_path||'/'||?2 FROM main.books WHERE workspace=?1)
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
        self.cached_view_links(workspace, source, doc, columns, None)
    }

    pub(super) fn cached_view_links(
        &self,
        workspace: i64,
        source: i64,
        doc: &Value,
        columns: &[&Value],
        catalog: Option<&super::filter::Catalog>,
    ) -> Result<Links> {
        let relations: HashMap<_, _> = array(&doc["keyValues"])
            .iter()
            .map(|field| &field["key"])
            .filter(|key| key["type"] == "relation")
            .map(|key| (text(&key["id"]), text(&key["relation"]["avID"])))
            .collect();
        // A hidden relation may still supply a visible rollup.
        let mut targets: BTreeMap<&str, Requested> = BTreeMap::new();
        for column in columns {
            let key = &column["key"];
            let rollup = &key["rollup"];
            if key["type"] == "relation" {
                let target = text(&key["relation"]["avID"]);
                targets.entry(target).or_default().relations.push(key);
            } else if key["type"] == "rollup"
                && !text(&rollup["keyID"]).is_empty()
                && let Some(target) = relations.get(text(&rollup["relationKeyID"]))
            {
                targets.entry(target).or_default().rollups.push(key);
            }
        }
        let mut links = Links::default();
        if targets.is_empty() {
            return Ok(links);
        }
        let mut budget = rollup::Budget::default();
        for (target, requested) in targets {
            let Some(file) = self.linked_file(workspace, target)? else {
                continue;
            };
            let loaded;
            let (target_revision, linked) = if file == source {
                (
                    self.0
                        .query_row("SELECT revision FROM resources WHERE id=?", [file], |r| {
                            r.get(0)
                        })?,
                    doc,
                )
            } else if let Some(cached) = catalog.and_then(|c| c.cached(target, file)) {
                cached
            } else {
                loaded = match self.av(file) {
                    Ok((_, rev, linked)) => (rev, linked),
                    Err(
                        crate::Error::Invalid(_)
                        | crate::Error::Db(rusqlite::Error::QueryReturnedNoRows),
                    ) => continue,
                    Err(e) => return Err(e),
                };
                (loaded.0, &loaded.1)
            };
            if linked["id"] != target {
                continue;
            }
            for key in &requested.relations {
                if super::relations::check_pair(doc, key, linked).is_ok() {
                    links.editable.insert(text(&key["id"]).to_owned());
                }
            }
            let mut labels = HashMap::new();
            for field in array(&linked["keyValues"])
                .iter()
                .filter(|f| f["key"]["type"] == "block")
            {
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
            // SiYuan renders a temporary target table before applying any
            // rollup filter. That pass fills otherwise missing target values.
            let defaults = file == source
                || array(&doc["keyValues"]).iter().any(|field| {
                    let rule = &field["key"]["rollup"];
                    field["key"]["type"] == "rollup"
                        && relations.get(text(&rule["relationKeyID"])) == Some(&target)
                        && has_filters(rule)
                });
            for key in requested.rollups {
                let id = text(&key["id"]).to_owned();
                match rollup::compute(doc, linked, target_revision, key, defaults, &mut budget) {
                    Ok(result) => {
                        links.outputs.insert(id, result);
                    }
                    Err(_) => {
                        links.invalid.insert(id);
                    }
                }
            }
            links.labels.insert(target.to_owned(), labels);
        }
        Ok(links)
    }
}
