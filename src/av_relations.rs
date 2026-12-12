//! Edits to existing relation fields use one snapshot and a revision for
//! each database. The caller supplies row IDs, never a target file path or
//! a reverse field ID. Resolve those from the stored relation definitions.
use super::{
    RelationCandidates, array, group_write, relation_candidates as candidates,
    relation_cells as cells, text,
};
use crate::{Error, Result, Store};
use serde_json::Value;
use std::collections::HashSet;

const MISSING: Error = Error::Invalid("关联数据库缺失、路径不符或存在多个副本");
const INVALID: Error = Error::Invalid("关联字段或主键配置无效");
const INCONSISTENT: Error = Error::Invalid("双向关联的字段或已有记录不一致，无法安全保存");
const LIMIT: usize = 10_000;

fn column<'a>(doc: &'a Value, field: &str) -> Result<&'a Value> {
    array(&doc["keyValues"])
        .iter()
        .find(|v| v["key"]["id"] == field)
        .ok_or(INVALID)
}

fn writable(doc: &Value, field: &str) -> Result<()> {
    if !matches!(doc["spec"].as_u64(), Some(1..=17)) || text(&doc["id"]).is_empty() {
        return Err(INVALID);
    }
    let tree = &doc["subItems"];
    if tree["enabled"] == true || tree["parentKeyID"] == field || tree["childrenKeyID"] == field {
        return Err(Error::Invalid("暂不支持编辑树形子项数据库的关联"));
    }
    let rules = &doc["automations"]["rules"];
    if !rules.is_null()
        && (!rules.is_array()
            || array(rules).iter().any(|r| {
                r["enabled"] == true
                    && r["trigger"] == "changed"
                    && (text(&r["keyID"]).is_empty() || r["keyID"] == field)
            }))
    {
        return Err(Error::Invalid("此关联包含暂不支持的自动化动作"));
    }
    Ok(())
}

fn config(key: &Value) -> Result<&Value> {
    let relation = &key["relation"];
    if key["type"] != "relation"
        || !relation.is_object()
        || text(&relation["avID"]).is_empty()
        || relation.get("isTwoWay").is_some_and(|v| !v.is_boolean())
        || relation.get("backKeyID").is_some_and(|v| !v.is_string())
        || (relation["isTwoWay"] == true) == text(&relation["backKeyID"]).is_empty()
    {
        return Err(INVALID);
    }
    Ok(relation)
}

pub(super) fn check_pair(source: &Value, key: &Value, target: &Value) -> Result<()> {
    let field = text(&key["id"]);
    let rel = config(key)?;
    writable(source, field)?;
    if target["id"] != rel["avID"] || !matches!(target["spec"].as_u64(), Some(1..=17)) {
        return Err(MISSING);
    }
    if rel["isTwoWay"] == true {
        let back = text(&rel["backKeyID"]);
        if source["id"] == target["id"] && field == back {
            return Err(INCONSISTENT);
        }
        writable(target, back)?;
        let other = config(&column(target, back)?["key"])?;
        if other["isTwoWay"] != true || other["avID"] != source["id"] || other["backKeyID"] != field
        {
            return Err(INCONSISTENT);
        }
    }
    Ok(())
}

fn primary_rows(doc: &Value) -> Result<HashSet<&str>> {
    let mut fields = array(&doc["keyValues"])
        .iter()
        .filter(|v| v["key"]["type"] == "block");
    let primary = fields.next().ok_or(INVALID)?;
    if fields.next().is_some() {
        return Err(INVALID);
    }
    let mut rows = HashSet::new();
    for cell in array(&primary["values"]) {
        if cell["type"] != "block"
            || !cell["block"].is_object()
            || !rows.insert(text(&cell["blockID"]))
        {
            return Err(INVALID);
        }
    }
    Ok(rows)
}

// An option merge may rewrite relation and rollup filters. Check the
// complete edge set once, without turning a schema edit into N row lookups.
pub(super) fn check_filter_pair(source: &Value, key: &Value, target: &Value) -> Result<()> {
    check_pair(source, key, target)?;
    let src = primary_rows(source)?;
    let dest = primary_rows(target)?;
    let forward = cells::read(column(source, text(&key["id"]))?)?;
    let rel = &key["relation"];
    let mut edges = HashSet::new();
    for (row, values) in forward {
        if !src.contains(row) || values.len() > LIMIT {
            return Err(INCONSISTENT);
        }
        for id in values.iter().map(text) {
            if !dest.contains(id) || rel["isTwoWay"] == true && !edges.insert((row, id)) {
                return Err(INCONSISTENT);
            }
        }
    }
    if rel["isTwoWay"] == true {
        for (row, values) in cells::read(column(target, text(&rel["backKeyID"]))?)? {
            if !dest.contains(row)
                || values.len() > LIMIT
                || values.iter().any(|id| !edges.remove(&(text(id), row)))
            {
                return Err(INCONSISTENT);
            }
        }
        if !edges.is_empty() {
            return Err(INCONSISTENT);
        }
    }
    Ok(())
}

struct Relation {
    source: Value,
    // For a self-relation there is only one in-memory document and one write.
    other: Option<Value>,
    target_id: i64,
    target_revision: i64,
    selected: Vec<String>,
    back: Option<BackChanges>,
}

impl Relation {
    fn target(&self) -> &Value {
        self.other.as_ref().unwrap_or(&self.source)
    }
}

struct BackChanges {
    field: String,
    updates: Vec<(String, Vec<String>)>,
}

fn owned_ids(values: &[Value]) -> Vec<String> {
    values.iter().map(|v| text(v).to_owned()).collect()
}

// Validate both directions even on reads. Borrow the reverse ID slices so
// a search or a sort does not copy every edge in the target database.
fn backlinks(
    target: &Value,
    field: &str,
    row: &str,
    previous: &HashSet<&str>,
    requested: Option<&[String]>,
) -> Result<BackChanges> {
    let reverse = cells::read(column(target, field)?)?;
    let mut found = 0;
    for (id, values) in &reverse {
        if values.iter().any(|v| v == row) {
            if !previous.contains(id) {
                return Err(INCONSISTENT);
            }
            found += 1;
        }
    }
    if found != previous.len() {
        return Err(INCONSISTENT);
    }
    let mut updates = Vec::new();
    if let Some(items) = requested {
        // A reverse cell has its own order. Only append or remove changed
        // links, without touching retained edges or their timestamps.
        let new: HashSet<_> = items.iter().map(String::as_str).collect();
        for id in items.iter().filter(|id| !previous.contains(id.as_str())) {
            let prior = reverse.get(id.as_str()).copied().unwrap_or_default();
            if prior.len() >= LIMIT {
                return Err(Error::Invalid("目标行的反向关联已达到一万条"));
            }
            let mut updated = owned_ids(prior);
            updated.push(row.to_owned());
            updates.push((id.clone(), updated));
        }
        for id in previous.difference(&new) {
            let mut updated = owned_ids(reverse[id]);
            updated.retain(|v| v != row);
            updates.push(((*id).to_owned(), updated));
        }
    }
    Ok(BackChanges {
        field: field.to_owned(),
        updates,
    })
}

impl Store {
    fn relation_scope(
        &self,
        id: i64,
        revision: i64,
        field: &str,
        row: &str,
        edit: Option<(i64, &[String])>,
    ) -> Result<Relation> {
        let (workspace, current, source) = self.av(id)?;
        if revision != current {
            return Err(Error::Conflict);
        }
        if self.linked_file(workspace, text(&source["id"]))? != Some(id) {
            return Err(MISSING);
        }
        let forward = column(&source, field)?;
        let rel = config(&forward["key"])?;
        let target_id = self
            .linked_file(workspace, text(&rel["avID"]))?
            .ok_or(MISSING)?;
        let (target_revision, other) = if target_id == id {
            (current, None)
        } else {
            let (_, revision, linked) = self.av(target_id)?;
            (revision, Some(linked))
        };
        if edit.is_some_and(|(version, _)| version != target_revision) {
            return Err(Error::Conflict);
        }
        let target = other.as_ref().unwrap_or(&source);
        check_pair(&source, &forward["key"], target)?;
        if !primary_rows(&source)?.contains(row) {
            return Err(INVALID);
        }
        let selected = cells::read(forward)?.remove(row).unwrap_or_default();
        if selected.len() > LIMIT {
            return Err(Error::Invalid("该单元格关联数量超过一万条"));
        }
        let rows = primary_rows(target)?;
        let previous: HashSet<_> = selected.iter().map(text).collect();
        if !previous.is_subset(&rows) {
            return Err(Error::Invalid("已关联的目标行缺失，无法安全更新"));
        }
        let requested = edit.map(|(_, ids)| ids);
        if let Some(items) = requested {
            let mut seen = HashSet::new();
            if items
                .iter()
                .any(|id| !rows.contains(id.as_str()) || !seen.insert(id))
            {
                return Err(Error::Invalid("请勿选择不存在或重复的关联记录"));
            }
            if let Some(eligible) = candidates::eligible(target, rel)?
                && items
                    .iter()
                    .any(|id| !previous.contains(id.as_str()) && !eligible.contains(id))
            {
                return Err(Error::Invalid("新增记录不符合此关联的候选筛选条件"));
            }
        }
        drop(rows);
        let back = if rel["isTwoWay"] == true {
            Some(backlinks(
                target,
                text(&rel["backKeyID"]),
                row,
                &previous,
                requested,
            )?)
        } else {
            None
        };
        let selected = owned_ids(selected);
        Ok(Relation {
            source,
            other,
            target_id,
            target_revision,
            selected,
            back,
        })
    }

    pub fn relation_candidates(
        &self,
        id: i64,
        revision: i64,
        field: &str,
        row: &str,
        keyword: &str,
        page: usize,
    ) -> Result<RelationCandidates> {
        let _read = self.0.unchecked_transaction()?;
        let scope = self.relation_scope(id, revision, field, row, None)?;
        let cfg = &column(&scope.source, field)?["key"]["relation"];
        candidates::page(
            scope.target(),
            cfg,
            &scope.selected,
            keyword,
            page,
            scope.target_revision,
        )
    }

    pub fn set_table_relation(
        &self,
        id: i64,
        revision: i64,
        field: &str,
        row: &str,
        target_revision: i64,
        items: Vec<String>,
    ) -> Result<()> {
        if items.len() > LIMIT {
            return Err(Error::Invalid("每个单元格最多选择一万条关联记录"));
        }
        let tx = self.0.unchecked_transaction()?;
        let mut scope =
            self.relation_scope(id, revision, field, row, Some((target_revision, &items)))?;
        if scope.selected == items {
            return Ok(());
        }
        let now: i64 = self.0.query_row(
            "SELECT CAST(unixepoch('subsec')*1000 AS INTEGER)",
            [],
            |r| r.get(0),
        )?;
        cells::update(
            &self.0,
            &mut scope.source,
            field,
            &[(row.to_owned(), items)],
            now,
        )?;
        let mut changed = HashSet::from([field.to_owned()]);
        if let Some(back_change) = scope.back.filter(|plan| !plan.updates.is_empty()) {
            let back = back_change.field.as_str();
            let back_updates = back_change.updates;
            if let Some(other) = &mut scope.other {
                cells::update_back(&self.0, other, back, &back_updates, now)?;
                group_write::refresh(&self.0, other, &HashSet::from([back.to_owned()]))?;
                self.write_table(scope.target_id, target_revision, other)?;
            } else {
                cells::update_back(&self.0, &mut scope.source, back, &back_updates, now)?;
                changed.insert(back.to_owned());
            }
        }
        group_write::refresh(&self.0, &mut scope.source, &changed)?;
        self.write_table(id, revision, &scope.source)?;
        tx.commit()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn pair(db: &Store) {
        db.0.execute_batch("INSERT INTO workspaces(id) VALUES(1); INSERT INTO main.books(name,workspace,source_path) VALUES ('Test',1,'test');")
            .unwrap();
        for (id, name, other, field, back) in [
            (1, "authors", "books", "works", "author"),
            (2, "books", "authors", "author", "works"),
        ] {
            let av = json!({"id":name,"spec":8,
                "keyValues":[
                    {"key":{"id":"title","type":"block"},"values":[{"id":"primary","type":"block","keyID":"title",
                        "blockID":name,"isDetached":true,"block":{"content":name,"updated":1}}]},
                    {"key":{"id":field,"type":"relation","relation":{"avID":other,"isTwoWay":true,"backKeyID":back}}}
                ],
                "views":[{"id":"v","type":"table","table":{}}]
            });
            db.0.execute(
                "INSERT INTO resources(id,workspace,path,data) VALUES(?,1,?,?)",
                rusqlite::params![
                    id,
                    format!("storage/av/{name}.json"),
                    serde_json::to_vec(&av).unwrap()
                ],
            )
            .unwrap();
        }
    }

    #[test]
    fn either_write_can_fail_without_leaving_a_half_link_or_advancing_a_revision() {
        for failure in [2, 1] {
            let db = Store::open(":memory:").unwrap();
            pair(&db);
            let snapshot = || [db.av(1).unwrap(), db.av(2).unwrap()];
            let before = snapshot();
            let change =
                || db.set_table_relation(1, 1, "works", "authors", 1, vec!["books".into()]);
            db.0.execute_batch(&format!(
                "CREATE TEMP TRIGGER abort_link BEFORE UPDATE ON resources
                WHEN OLD.id={failure} BEGIN SELECT RAISE(ABORT,'test write error'); END;"
            ))
            .unwrap();
            assert!(matches!(change(), Err(Error::Db(_))));
            assert_eq!(snapshot(), before);
            db.0.execute_batch("DROP TRIGGER abort_link;").unwrap();
            change().unwrap();
            let after = snapshot();
            for (i, expected) in ["books", "authors"].iter().enumerate() {
                assert_eq!(after[i].1, 2);
                assert_eq!(
                    after[i].2["keyValues"][1]["values"][0]["relation"]["blockIDs"],
                    json!([expected])
                );
            }
        }
    }

    #[test]
    fn second_connection_cannot_apply_a_selection_from_a_stale_picker() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("notes.sqlite");
        let db = Store::open(&file).unwrap();
        pair(&db);
        let other = Store::open(&file).unwrap();
        let page = db
            .relation_candidates(1, 1, "works", "authors", "", 1)
            .unwrap();
        assert_eq!(page.items[0].id, "books");
        // A concurrent title change only advances the target's revision.
        other
            .save_table(
                2,
                1,
                vec![super::super::CellEdit {
                    column: "title".into(),
                    row: "books".into(),
                    text: "new".into(),
                }],
            )
            .unwrap();
        assert!(matches!(
            db.set_table_relation(
                1,
                1,
                "works",
                "authors",
                page.target_revision,
                vec!["books".into()]
            ),
            Err(Error::Conflict)
        ));
        assert_eq!(db.av(1).unwrap().1, 1);
        let page = db
            .relation_candidates(1, 1, "works", "authors", "", 1)
            .unwrap();
        assert_eq!(page.items[0].label, "new");
        db.set_table_relation(
            1,
            1,
            "works",
            "authors",
            page.target_revision,
            vec!["books".into()],
        )
        .unwrap();
        assert_eq!(other.av(2).unwrap().1, 3);
        assert_eq!(
            other
                .relation_candidates(2, 3, "author", "books", "", 1)
                .unwrap()
                .selected[0]
                .id,
            "authors"
        );
    }

    #[test]
    fn tree_edges_and_enabled_change_automations_do_not_use_the_plain_relation_editor() {
        let db = Store::open(":memory:").unwrap();
        pair(&db);
        let original = db.av(1).unwrap().2;
        for (name, value) in [
            (
                "automations",
                json!({"rules":[{"trigger":"changed","enabled":true,"keyID":"works"}]}),
            ),
            ("subItems", json!({"parentKeyID":"works","enabled":true})),
        ] {
            let mut av = original.clone();
            av[name] = value;
            db.0.execute(
                "UPDATE resources SET data=? WHERE id=1",
                [serde_json::to_vec(&av).unwrap()],
            )
            .unwrap();
            assert!(!db.table(1).unwrap().rows[0].cells[1].editable);
            assert!(
                db.relation_candidates(1, 1, "works", "authors", "", 1)
                    .is_err()
            );
            assert!(
                db.set_table_relation(1, 1, "works", "authors", 1, vec!["books".into()])
                    .is_err()
            );
            assert_eq!(db.av(1).unwrap().2, av);
            assert_eq!(db.av(2).unwrap().1, 1);
        }
    }
}
