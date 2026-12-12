use crate::{Error, Result, Store};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
type Labels = HashMap<(String, String), String>;

#[derive(Serialize, Debug)]
pub struct Column {
    pub id: String,
    pub name: String,
    pub kind: String,
}
#[derive(Serialize, Debug)]
pub struct Cell {
    pub text: String,
    pub editable: bool,
}
#[derive(Serialize, Debug)]
pub struct Row {
    pub id: String,
    pub cells: Vec<Cell>,
}
#[derive(Serialize, Debug)]
pub struct Table {
    pub revision: i64,
    pub name: String,
    pub columns: Vec<Column>,
    pub rows: Vec<Row>,
}
#[derive(Deserialize)]
pub struct CellEdit {
    pub column: String,
    pub row: String,
    pub text: String,
}

fn invalid() -> Error {
    Error::Invalid("数据库视图格式或单元格无效")
}
fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}
fn array(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn content(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(_) | Value::Bool(_) => v.to_string(),
        _ => String::new(),
    }
}
fn is_editable(cell: &Value) -> bool {
    match text(&cell["type"]) {
        "block" => cell["isDetached"] == true && cell["block"]["content"].is_string(),
        "number" => cell["number"].is_object(),
        "text" | "url" | "email" | "phone" => cell[text(&cell["type"])]["content"].is_string(),
        _ => false,
    }
}
fn cell_text(key: &Value, value: &Value, labels: &Labels) -> String {
    let kind = text(&key["type"]);
    match kind {
        "relation" => array(&value["relation"]["blockIDs"])
            .iter()
            .map(|id| {
                labels
                    .get(&(
                        text(&key["relation"]["avID"]).to_owned(),
                        text(id).to_owned(),
                    ))
                    .map(String::as_str)
                    .unwrap_or(text(id))
            })
            .collect::<Vec<_>>()
            .join("、"),
        "select" | "mSelect" | "mAsset" => array(
            &value[if kind == "mAsset" {
                "mAsset"
            } else {
                "mSelect"
            }],
        )
        .iter()
        .map(|v| text(&v["content"]))
        .collect::<Vec<_>>()
        .join("、"),
        "number" if value["number"]["isNotEmpty"] == false => String::new(),
        "checkbox" => if value["checkbox"]["checked"] == true {
            "☑"
        } else {
            "☐"
        }
        .into(),
        _ => content(&value[kind]["content"]),
    }
}

impl Store {
    fn av(&self, id: i64) -> Result<(i64, i64, Value)> {
        let (workspace,revision,bytes):(i64,i64,Vec<u8>)=self.0.query_row(
    "SELECT workspace,revision,coalesce(edited,data) FROM resources WHERE id=? AND ('/'||path) LIKE '%/storage/av/%.json'",
    [id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
        let doc: Value = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
        if !doc["keyValues"].is_array() {
            return Err(invalid());
        }
        Ok((workspace, revision, doc))
    }
    fn linked_labels(&self, workspace: i64, doc: &Value) -> Result<Labels> {
        let mut labels = Labels::new();
        let mut q=self.0.prepare("SELECT id FROM resources WHERE workspace=? AND ('/'||path) LIKE '%/storage/av/%.json' AND path LIKE ?")?;
        for field in array(&doc["keyValues"]) {
            let target = text(&field["key"]["relation"]["avID"]);
            if target.is_empty()
                || !target
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-')
            {
                continue;
            }
            let ids = q.query_map(params![workspace, format!("%/{target}.json")], |r| r.get(0))?;
            for id in ids {
                let (_, _, linked) = self.av(id?)?;
                if text(&linked["id"]) != target {
                    continue;
                }
                for f in array(&linked["keyValues"])
                    .iter()
                    .filter(|f| f["key"]["type"] == "block")
                {
                    for entry in array(&f["values"]) {
                        labels.insert(
                            (target.to_owned(), text(&entry["blockID"]).into()),
                            text(&entry["block"]["content"]).into(),
                        );
                    }
                }
            }
        }
        Ok(labels)
    }
    pub fn table(&self, id: i64) -> Result<Table> {
        let (workspace, revision, doc) = self.av(id)?;
        let fields = array(&doc["keyValues"]);
        let labels = self.linked_labels(workspace, &doc)?;
        let mut columns = Vec::new();
        let mut cells = HashMap::new();
        let mut order = Vec::new();
        let mut seen = std::collections::HashSet::new();
        if let Some(table) = array(&doc["views"]).iter().find(|v| v["type"] == "table") {
            for row in array(&table["table"]["rowIds"]) {
                if row.is_string() && seen.insert(text(row)) {
                    order.push(text(row))
                }
            }
        }
        for field in fields {
            let key = &field["key"];
            let key_id = text(&key["id"]);
            columns.push(Column {
                id: key_id.into(),
                kind: text(&key["type"]).into(),
                name: text(&key["name"]).into(),
            });
            for cell in array(&field["values"]) {
                let row = text(&cell["blockID"]);
                if row.is_empty() {
                    continue;
                }
                if seen.insert(row) {
                    order.push(row)
                }
                cells.insert((key_id, row), cell);
            }
        }
        let rows = order
            .into_iter()
            .map(|row| {
                let values = fields
                    .iter()
                    .map(|field| {
                        let key = &field["key"];
                        let cell = cells
                            .get(&(text(&key["id"]), row))
                            .copied()
                            .unwrap_or(&Value::Null);
                        let value = if key["type"] == "rollup"
                            && key["rollup"]["calc"]["operator"] == "Count all"
                        {
                            let relation = cells.get(&(text(&key["rollup"]["relationKeyID"]), row));
                            relation
                                .map(|v| array(&v["relation"]["blockIDs"]).len())
                                .unwrap_or(0)
                                .to_string()
                        } else {
                            cell_text(key, cell, &labels)
                        };
                        Cell {
                            text: value,
                            editable: is_editable(cell),
                        }
                    })
                    .collect();
                Row {
                    id: row.into(),
                    cells: values,
                }
            })
            .collect();
        Ok(Table {
            name: text(&doc["name"]).into(),
            columns,
            rows,
            revision,
        })
    }
    pub fn save_table(&self, id: i64, revision: i64, edits: Vec<CellEdit>) -> Result<()> {
        let (_, current, mut doc) = self.av(id)?;
        if current != revision {
            return Err(Error::Conflict);
        }
        if edits.is_empty() || edits.len() > 4096 {
            return Err(invalid());
        }
        let now: i64 = self.0.query_row(
            "SELECT CAST(unixepoch('subsec')*1000 AS INTEGER)",
            [],
            |r| r.get(0),
        )?;
        for edit in edits {
            if edit.text.contains('\0') || edit.text.len() > 1024 * 1024 {
                return Err(invalid());
            }
            let field = doc["keyValues"]
                .as_array_mut()
                .ok_or_else(invalid)?
                .iter_mut()
                .find(|f| f["key"]["id"] == edit.column)
                .ok_or_else(invalid)?;
            let kind = text(&field["key"]["type"]).to_owned();
            let cell = field["values"]
                .as_array_mut()
                .ok_or_else(invalid)?
                .iter_mut()
                .find(|v| v["blockID"] == edit.row)
                .ok_or_else(invalid)?;
            if !is_editable(cell) || cell["type"] != kind {
                return Err(invalid());
            }
            cell["updatedAt"] = json!(now);
            if kind == "number" {
                let raw = edit.text.trim();
                let number = if raw.is_empty() {
                    0.0
                } else {
                    raw.parse::<f64>()
                        .map_err(|_| Error::Invalid("请输入数字"))?
                };
                if !number.is_finite() {
                    return Err(invalid());
                }
                cell["number"]["content"] = json!(number);
                cell["number"]["isNotEmpty"] = json!(!raw.is_empty());
                cell["number"]["formattedContent"] = json!("");
            } else {
                cell[&kind]["content"] = json!(edit.text);
                if kind == "block" {
                    cell["block"]["updated"] = json!(now)
                }
            }
        }
        let bytes = serde_json::to_vec_pretty(&doc).map_err(|_| invalid())?;
        if self.0.execute(
            "UPDATE resources SET edited=?, revision=revision+1 WHERE id=? AND revision=?",
            params![bytes, id, revision],
        )? != 1
        {
            return Err(Error::Conflict);
        }
        Ok(())
    }
}
