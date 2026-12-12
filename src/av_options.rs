//! Choice definitions are shared by all layouts of a database. They are
//! addressed by their original names, not by a position in a filtered view.
use super::{
    array, can_add_view, choices, filter, group_write, groups, invalid, option_refs, text,
};
use crate::{Error, Result, Store};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

#[derive(Serialize, Debug)]
pub struct ChoiceOption {
    pub name: String,
    pub color: String,
    pub desc: String,
    pub uses: usize,
}

#[derive(Serialize, Debug)]
pub struct OptionField {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub options: Vec<ChoiceOption>,
}

#[derive(Deserialize, Debug)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum OptionEdit {
    Add {
        name: String,
        color: String,
        desc: String,
    },
    Update {
        old: String,
        name: String,
        color: String,
        desc: String,
    },
    Remove {
        old: String,
    },
    Reorder {
        names: Vec<String>,
    },
}

pub(super) fn describe(field: &Value) -> Option<OptionField> {
    let key = &field["key"];
    if !matches!(text(&key["type"]), "select" | "mSelect") {
        return None;
    }
    let colors = match &key["options"] {
        Value::Null => HashMap::new(),
        Value::Array(v) if v.is_empty() => HashMap::new(),
        _ => choices::catalog(key)?,
    };
    if colors.contains_key(groups::DEFAULT) {
        return None;
    }

    // Count all stored selections, including rows hidden by a view filter.
    let mut counts = HashMap::<&str, usize>::new();
    let mut ids = HashSet::new();
    for cell in array(&field["values"]) {
        if !choices::editable(key, cell, Some(&colors)) || !ids.insert(text(&cell["id"])) {
            return None;
        }
        for choice in array(&cell["mSelect"]) {
            if choice.get("color").is_some_and(|v| !v.is_string()) {
                return None;
            }
            *counts.entry(text(&choice["content"])).or_default() += 1;
        }
    }
    let mut options = Vec::with_capacity(colors.len());
    for entry in array(&key["options"]) {
        let name = text(&entry["name"]);
        if entry.get("desc").is_some_and(|v| !v.is_string()) {
            return None;
        }
        options.push(ChoiceOption {
            name: name.into(),
            color: colors[name].into(),
            desc: text(&entry["desc"]).into(),
            uses: counts.get(name).copied().unwrap_or_default(),
        });
    }
    Some(OptionField {
        id: text(&key["id"]).into(),
        name: text(&key["name"]).into(),
        kind: text(&key["type"]).into(),
        options,
    })
}

pub(super) fn fields(doc: &Value) -> Vec<OptionField> {
    if !can_add_view(doc) || text(&doc["id"]).is_empty() {
        return vec![];
    }
    array(&doc["keyValues"])
        .iter()
        .filter_map(describe)
        .collect()
}

// Require an exact permutation. No payload-supplied color, description or
// extension data can replace the stored definition during a move.
fn reorder(column: &mut Value, names: &[String]) -> Result<bool> {
    let entries = column["key"]["options"]
        .as_array_mut()
        .ok_or_else(invalid)?;
    let mismatch = Error::Invalid("排序需要包含该列的每个选项，且不能重复");
    if names.is_empty() || names.len() != entries.len() {
        return Err(mismatch);
    }
    if entries.iter().zip(names).all(|(o, n)| o["name"] == *n) {
        return Ok(false);
    }
    let mut positions: HashMap<_, _> = entries
        .iter()
        .enumerate()
        .map(|(i, entry)| (text(&entry["name"]), i))
        .collect();
    let order = names
        .iter()
        .map(|name| positions.remove(name.as_str()))
        .collect::<Option<Vec<_>>>()
        .ok_or(mismatch)?;
    *entries = order.into_iter().map(|i| entries[i].take()).collect();
    Ok(true)
}

struct Change<'a> {
    old: Option<&'a str>,
    new: Option<(&'a str, &'a str, &'a str)>,
    index: usize,
    update_references: bool,
}

impl<'a> Change<'a> {
    fn checked(
        field: &OptionField,
        old: Option<&'a str>,
        new: Option<(&'a str, &'a str, &'a str)>,
    ) -> Result<Self> {
        let index = if let Some(old) = old {
            field
                .options
                .iter()
                .position(|o| o.name == old)
                .ok_or(Error::Invalid("原选项不存在，请刷新后重试"))?
        } else {
            field.options.len()
        };
        let Some((name, color, desc)) = new else {
            return Ok(Self {
                old,
                new: None,
                index,
                update_references: true,
            });
        };
        let (name, desc) = (name.trim(), desc.trim());
        if name.is_empty()
            || name == groups::DEFAULT
            || name.len() > 4096
            || name.chars().any(char::is_control)
        {
            return Err(Error::Invalid("请输入有效的选项名称"));
        }
        if field
            .options
            .iter()
            .enumerate()
            .any(|(i, o)| i != index && o.name == name)
        {
            return Err(Error::Invalid("同一列中已有同名选项"));
        }
        if desc.len() > 65536 || desc.contains('\0') {
            return Err(Error::Invalid("选项说明过长或含有空字符"));
        }
        let previous = field.options.get(index);
        let color_changed = previous.is_none_or(|o| o.color != color);
        if color_changed
            && !color
                .parse::<u8>()
                .is_ok_and(|i| (1..=14).contains(&i) && i.to_string() == color)
        {
            return Err(Error::Invalid("请选择内置颜色，或保留原来的颜色"));
        }
        Ok(Self {
            old,
            new: Some((name, color, desc)),
            index,
            update_references: old.is_some_and(|from| from != name || color_changed),
        })
    }

    fn apply(&self, column: &mut Value) -> Result<()> {
        let key = &mut column["key"];
        if key["options"].is_null() {
            key["options"] = json!([]);
        }
        let options = key["options"].as_array_mut().ok_or_else(invalid)?;
        if let Some((name, color, desc)) = self.new {
            if self.old.is_none() {
                options.push(json!({"name":name,"color":color,"desc":desc}));
            } else {
                let entry = &mut options[self.index];
                entry["name"] = json!(name);
                if entry["color"] != color {
                    entry["color"] = json!(color);
                    entry
                        .as_object_mut()
                        .ok_or_else(invalid)?
                        .remove("resolvedColor");
                }
                entry["desc"] = json!(desc);
            }
        } else {
            options.remove(self.index);
            if options.is_empty() {
                key.as_object_mut().ok_or_else(invalid)?.remove("options");
            }
        }
        if self.update_references {
            let old = self.old.ok_or_else(invalid)?;
            if let Some(values) = column.get_mut("values").and_then(Value::as_array_mut) {
                for cell in values {
                    self.update_cell(cell, old)?;
                }
            }
        }
        Ok(())
    }

    // Native definition changes retain the cell (including its timestamps)
    // after the last selection is cleared. Unrelated choices keep their order.
    fn update_cell(&self, cell: &mut Value, old: &str) -> Result<()> {
        let Some(items) = cell.get_mut("mSelect").and_then(Value::as_array_mut) else {
            return Ok(());
        };
        let Some(i) = items.iter().position(|v| v["content"] == old) else {
            return Ok(());
        };
        if let Some((name, color, _)) = self.new {
            let item = &mut items[i];
            item["content"] = json!(name);
            if item["color"] != color {
                item["color"] = json!(color);
                item.as_object_mut()
                    .ok_or_else(invalid)?
                    .remove("resolvedColor");
            }
        } else {
            items.remove(i);
            if items.is_empty() {
                cell.as_object_mut().ok_or_else(invalid)?.remove("mSelect");
            }
        }
        Ok(())
    }
}

// Native Protyle sends the full option list before choosing a newly
// created value. Preserve all stored attributes, including those not in
// the frontend contract. Renames, deletion and recoloring need a separate
// workspace-wide reference transaction and are not implied by this list.
pub(super) fn renderer_options(
    db: &rusqlite::Connection,
    doc: &mut Value,
    field: &str,
    data: &Value,
) -> Result<()> {
    let options = data
        .as_array()
        .filter(|v| !v.is_empty() && v.len() <= 1024)
        .ok_or_else(invalid)?;
    if !can_add_view(doc) {
        return Err(invalid());
    }
    let column = doc["keyValues"]
        .as_array_mut()
        .ok_or_else(invalid)?
        .iter_mut()
        .find(|kv| kv["key"]["id"] == field)
        .ok_or_else(invalid)?;
    let start = describe(column).ok_or_else(invalid)?;
    if options.len() < start.options.len()
        || !super::fields::canonical(&column["key"], &["options"])
    {
        return Err(invalid());
    }
    let mut names = Vec::with_capacity(options.len());
    let mut unique = HashSet::new();
    for entry in options {
        let name = entry["name"]
            .as_str()
            .filter(|s| s.trim() == *s)
            .ok_or_else(invalid)?;
        let color = entry["color"].as_str().ok_or_else(invalid)?;
        let desc = entry
            .get("desc")
            .map_or(Some(""), Value::as_str)
            .ok_or_else(invalid)?;
        if !unique.insert(name)
            || desc.trim() != desc
            || entry.as_object().is_none_or(|m| {
                m.keys()
                    .any(|k| !matches!(k.as_str(), "name" | "color" | "desc" | "resolvedColor"))
            })
        {
            return Err(invalid());
        }
        let old = start.options.iter().find(|o| o.name == name);
        if old.is_some_and(|o| o.color != color) {
            return Err(invalid());
        }
        let change = Change::checked(&start, old.map(|_| name), Some((name, color, desc)))?;
        if old.is_none_or(|o| o.desc != desc) {
            change.apply(column)?;
        }
        names.push(name.to_owned());
    }
    reorder(column, &names)?;
    group_write::option_changed(db, doc, field, None, None, &HashSet::new())?;
    Ok(())
}

// AVs are stored either at the workspace root or directly under a notebook.
// An asset with a similar path cannot be an AV or a dependency.
fn database_id<'a>(path: &'a str, books: &HashSet<String>) -> Option<&'a str> {
    let file = if let Some(rest) = path.strip_prefix("storage/av/") {
        rest
    } else {
        let (book, rest) = path.split_once("/storage/av/")?;
        if !books.contains(book) || book.contains('/') {
            return None;
        }
        rest
    };
    let id = file.strip_suffix(".json")?;
    (!id.is_empty() && !id.contains('/')).then_some(id)
}

impl Store {
    // Restrict the search to the current workspace. A literal reference to the
    // AV ID is cheap to find in the blob. Escaped JSON strings must also be
    // parsed so a \u0032 in an ID cannot cause a missed dependency.
    pub(super) fn option_sources(
        &self,
        workspace: i64,
        id: i64,
        target: &str,
        scan: bool,
    ) -> Result<Vec<(i64, String)>> {
        let books = self
            .0
            .prepare(
                "SELECT source_path FROM main.books WHERE workspace=? AND source_path IS NOT NULL",
            )?
            .query_map([workspace], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<HashSet<_>>>()?;
        let mut query = self.0.prepare(
            "SELECT id, path, CASE WHEN ?3 AND id != ?4 THEN
                (instr(coalesce(edited,data),cast(?2 AS blob)) > 0
                 AND instr(lower(CAST(coalesce(edited,data) AS TEXT)),'avid') > 0)
                OR instr(coalesce(edited,data),x'5c75') > 0
                ELSE 0 END
             FROM resources WHERE workspace=?1 AND ('/'||path) LIKE '%/storage/av/%.json' ORDER BY id"
        )?;
        let mut entries = query.query(params![workspace, target, scan, id])?;
        let mut sources = Vec::new();
        let mut found = false;
        while let Some(row) = entries.next()? {
            let path: String = row.get(1)?;
            let Some(key) = database_id(&path, &books) else {
                continue;
            };
            let current = row.get::<_, i64>(0)?;
            if key == target {
                if found || current != id {
                    return Err(Error::Invalid("数据库 ID 对应多个文件，无法安全修改选项"));
                }
                found = true;
            } else if row.get::<_, bool>(2)? {
                sources.push((current, key.to_owned()));
            }
        }
        if !found {
            return Err(Error::Invalid("数据库 ID 与文件路径不一致"));
        }
        Ok(sources)
    }

    pub fn edit_table_option(
        &self,
        id: i64,
        revision: i64,
        field: &str,
        edit: OptionEdit,
    ) -> Result<()> {
        let tx = self.0.unchecked_transaction()?;
        let (workspace, current, mut doc) = self.av(id)?;
        if current != revision {
            return Err(Error::Conflict);
        }
        let target = text(&doc["id"]).to_owned();
        if !can_add_view(&doc) || target.is_empty() {
            return Err(invalid());
        }
        let column = doc["keyValues"]
            .as_array_mut()
            .ok_or_else(invalid)?
            .iter_mut()
            .find(|kv| kv["key"]["id"] == field)
            .ok_or_else(invalid)?;
        let definition =
            describe(column).ok_or(Error::Invalid("该列的选项或已有选择不完整，无法安全更新"))?;
        let change = match &edit {
            OptionEdit::Add { name, color, desc } => {
                Change::checked(&definition, None, Some((name, color, desc)))?
            }
            OptionEdit::Update {
                old,
                name,
                color,
                desc,
            } => Change::checked(&definition, Some(old), Some((name, color, desc)))?,
            OptionEdit::Remove { old } => Change::checked(&definition, Some(old), None)?,
            OptionEdit::Reorder { names } => {
                self.option_sources(workspace, id, &target, false)?;
                if reorder(column, names)? {
                    group_write::option_changed(
                        &self.0,
                        &mut doc,
                        field,
                        None,
                        None,
                        &HashSet::new(),
                    )?;
                    self.write_table(id, revision, &doc)?;
                    tx.commit()?;
                }
                return Ok(());
            }
        };
        let sources = self.option_sources(workspace, id, &target, change.update_references)?;
        // setAttrViewColOptionDesc writes the definition only. In particular
        // it leaves per-group snapshots alone until the next regeneration.
        if let Some((_, _, desc)) = change.new
            && change.old.is_some()
            && !change.update_references
        {
            if definition.options[change.index].desc != desc {
                column["key"]["options"][change.index]["desc"] = json!(desc);
                self.write_table(id, revision, &doc)?;
                tx.commit()?;
            }
            return Ok(());
        }
        change.apply(column)?;
        let mut affected = HashSet::new();
        if change.update_references {
            let old = change.old.ok_or_else(invalid)?;
            let replacement = change.new.map(|(name, color, _)| (name, color));
            // Removing the final operand can also unhide rows in a view
            // grouped on a different field. Keep just its previous filters.
            let rules: Vec<_> = if replacement.is_none() {
                array(&doc["views"])
                    .iter()
                    .map(|v| filter::rules(v).clone())
                    .collect()
            } else {
                Vec::new()
            };
            option_refs::rewrite(&mut doc, true, &target, field, old, replacement)?;
            for (view, before) in array(&doc["views"]).iter().zip(rules) {
                if *filter::rules(view) != before {
                    affected.insert(text(&view["id"]).to_owned());
                }
            }
            for (other_id, key) in sources {
                let (_, version, mut related) = self.av(other_id)?;
                if !array(&related["keyValues"])
                    .iter()
                    .any(|kv| kv["key"]["relation"]["avID"] == target)
                {
                    continue;
                }
                if related["id"] != key || !matches!(related["spec"].as_u64(), Some(1..=17)) {
                    return Err(Error::Invalid("关联数据库的标识或版本不受支持"));
                }
                if option_refs::rewrite(&mut related, false, &target, field, old, replacement)? {
                    self.write_table(other_id, version, &related)?;
                }
            }
        }
        group_write::option_changed(
            &self.0,
            &mut doc,
            field,
            change.old,
            change.new.map(|v| v.0),
            &affected,
        )?;
        self.write_table(id, revision, &doc)?;
        tx.commit()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(db: &Store, id: i64, workspace: i64, path: &str, data: &str) {
        db.0.execute(
            "INSERT INTO resources(id,workspace,path,data) VALUES(?,?,?,?)",
            params![id, workspace, path, data.as_bytes()],
        )
        .unwrap();
    }

    fn fixture() -> Store {
        let db = Store::open(":memory:").unwrap();
        db.0.execute_batch("INSERT INTO workspaces(id) VALUES (10),(11);
            INSERT INTO main.books(name,workspace,source_path) VALUES ('One',10,'book'),('Two',11,'book');").unwrap();
        let source = json!({"id":"primary","spec":8,
            "views":[{"id":"table","type":"table","table":{}}],
            "keyValues":[{"key":{"id":"pk","type":"block"}},
                {"key":{"id":"task","type":"select","options":[{"name":"todo","color":"3"}]}}]});
        let filter = json!({"column":"task","operator":"Is","value":{"type":"select",
            "mSelect":[{"content":"todo","color":"3","resolvedColor":{"light":"old"}}]}});
        let linked = json!({"id":"other","spec":8,
            "views":[{"id":"table2","type":"table","table":{},"filters":[filter]}],
            "keyValues":[{"key":{"id":"pk","type":"block"}},
                {"key":{"id":"relation","type":"relation","relation":{
                    "avID":"primary","candidateFilters":[filter]}}},
                {"key":{"id":"summary","type":"rollup","rollup":{
                    "relationKeyID":"relation","filters":[filter]}}}]});
        put(&db, 1, 10, "storage/av/primary.json", &source.to_string());
        put(
            &db,
            2,
            10,
            "book/storage/av/other.json",
            &linked.to_string().replace("primary", r"\u0070rimary"),
        );
        put(
            &db,
            3,
            11,
            "book/storage/av/other.json",
            &linked.to_string(),
        );
        put(
            &db,
            4,
            10,
            "assets/storage/av/other.json",
            &linked.to_string(),
        );
        put(
            &db,
            5,
            10,
            "storage/av/third.json",
            &linked.to_string().replace("other", "third"),
        );
        db
    }

    fn rename(db: &Store) -> Result<()> {
        db.edit_table_option(
            1,
            1,
            "task",
            OptionEdit::Update {
                old: "todo".into(),
                name: "done".into(),
                color: "8".into(),
                desc: "".into(),
            },
        )
    }

    fn state(db: &Store) -> Vec<(i64, i64, Value)> {
        (1..=5).map(|i| db.av(i).unwrap()).collect()
    }

    #[test]
    fn update_references_without_touching_similarly_named_assets_or_other_workspaces() {
        let db = fixture();
        let original = state(&db);
        rename(&db).unwrap();
        for id in [2, 5] {
            let (_, revision, doc) = db.av(id).unwrap();
            assert_eq!(revision, 2);
            for filters in [
                &doc["keyValues"][1]["key"]["relation"]["candidateFilters"],
                &doc["keyValues"][2]["key"]["rollup"]["filters"],
            ] {
                assert_eq!(
                    filters[0]["value"]["mSelect"],
                    json!([{"content":"done","color":"8"}])
                );
            }
            assert_eq!(doc["views"], original[id as usize - 1].2["views"]);
        }
        assert!(matches!(rename(&db), Err(Error::Conflict)));
        db.edit_table_option(1, 2, "task", OptionEdit::Remove { old: "done".into() })
            .unwrap();
        for id in [2, 5] {
            let (_, revision, doc) = db.av(id).unwrap();
            assert_eq!(revision, 3);
            assert!(
                doc["keyValues"][1]["key"]["relation"]
                    .get("candidateFilters")
                    .is_none()
            );
            assert!(
                doc["keyValues"][2]["key"]["rollup"]
                    .get("filters")
                    .is_none()
            );
        }
        assert_eq!(state(&db)[2..4], original[2..4]);
        let changed: i64 =
            db.0.query_row(
                "SELECT count(*) FROM resources WHERE edited IS NOT NULL",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(changed, 3);
        for (i, (_, _, expected)) in original.iter().enumerate() {
            let data: Vec<u8> =
                db.0.query_row("SELECT data FROM resources WHERE id=?", [i + 1], |r| {
                    r.get(0)
                })
                .unwrap();
            assert_eq!(serde_json::from_slice::<Value>(&data).unwrap(), *expected);
        }
    }

    #[test]
    fn failure_on_either_related_or_final_source_write_rolls_back_all_revisions() {
        for failure in [5, 1] {
            let db = fixture();
            let original = state(&db);
            db.0.execute_batch(&format!(
                "CREATE TEMP TRIGGER fail_write BEFORE UPDATE ON resources WHEN OLD.id={failure}
                 BEGIN SELECT RAISE(ABORT, 'write failed'); END;"
            ))
            .unwrap();
            assert!(rename(&db).is_err());
            assert_eq!(state(&db), original);
            db.0.execute_batch("DROP TRIGGER fail_write").unwrap();
            rename(&db).unwrap();
            assert_eq!(db.av(1).unwrap().1, 2);
        }
    }

    #[test]
    fn reject_conflicting_file_names_and_corrupt_related_files() {
        for (path, bytes) in [
            ("book/storage/av/primary.json", "{}"),
            (
                "storage/av/broken.json",
                r#"{"keyValues":[{"key":{"relation":{"avID":"primary"}}"#,
            ),
            (
                "storage/av/broken.json",
                r#"{"id":"broken","id":"duplicate","keyValues":[{"key":{"id":"r","type":"relation","relation":{"avID":"primary"}}}]}"#,
            ),
        ] {
            let db = fixture();
            let original = state(&db);
            put(&db, 6, 10, path, bytes);
            assert!(rename(&db).is_err());
            assert_eq!(state(&db), original);
        }
    }
}
