use crate::{Error, Result, Store, blocks};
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
    pub can_add_row: bool,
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
    let kind = text(&cell["type"]);
    if !cell[kind]["rich"].is_null() || !text(&cell[kind]["richBlockDOM"]).is_empty() {
        return false;
    }
    match kind {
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

fn row_order(view: &Value) -> &[Value] {
    if !array(&view["itemIds"]).is_empty() {
        return array(&view["itemIds"]);
    }
    match text(&view["type"]) {
        "gallery" => array(&view["gallery"]["cardIds"]),
        _ => array(&view["table"]["rowIds"]),
    }
}

// Only handle layouts where appending a detached item needs no group or filter defaults.
fn can_add_row(doc: &Value) -> bool {
    let mut primary = 0;
    let mut keys = std::collections::HashSet::new();
    for field in array(&doc["keyValues"]) {
        let key = &field["key"];
        let id = text(&key["id"]);
        if id.is_empty()
            || !keys.insert(id)
            || key["date"]["autoFillNow"] == true
            || (!field["values"].is_null() && !field["values"].is_array())
        {
            return false;
        }
        primary += usize::from(key["type"] == "block");
    }
    let views = array(&doc["views"]);
    primary == 1
        && matches!(doc["spec"].as_u64(), Some(1..=17))
        && views.iter().any(|v| v["type"] == "table")
        && views.iter().all(|v| {
            let kind = text(&v["type"]);
            matches!(kind, "table" | "gallery")
                && v[kind].is_object()
                && v["group"].is_null()
                && array(&v["groups"]).is_empty()
                && array(&v[kind]["filters"]).is_empty()
                && array(&v["filters"]).iter().all(|f| {
                    f["column"] == ""
                        && f["operator"] == ""
                        && f["value"].is_null()
                        && array(&f["filters"]).is_empty()
                })
        })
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
            for row in row_order(table) {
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
            can_add_row: can_add_row(&doc),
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
        self.write_table(id, revision, &doc)
    }
    pub fn add_table_row(&self, id: i64, revision: i64, title: &str) -> Result<String> {
        let (_, current, mut doc) = self.av(id)?;
        if current != revision {
            return Err(Error::Conflict);
        }
        let title = title.trim();
        if title.is_empty() || title.len() > 4096 || title.contains(['\0', '\r', '\n']) {
            return Err(Error::Invalid("请填写有效的行标题"));
        }
        if !can_add_row(&doc) {
            return Err(Error::Invalid("此视图暂不支持添加独立行"));
        }
        let stamp = blocks::stamp(&self.0)?;
        let row = blocks::new_id(&self.0, &stamp)?;
        let now: i64 = self.0.query_row(
            "SELECT CAST(unixepoch('subsec')*1000 AS INTEGER)",
            [],
            |r| r.get(0),
        )?;
        let spec = doc["spec"].as_u64().ok_or_else(invalid)?;
        let mut order = Vec::new();
        for field in doc["keyValues"].as_array_mut().ok_or_else(invalid)? {
            let key = &field["key"];
            let kind = text(&key["type"]);
            let value = match kind {
                "block" => {
                    let mut block = json!({"content":title,"created":now,"updated":now});
                    for item in array(&field["values"]) {
                        let existing = text(&item["blockID"]);
                        if existing.is_empty() || existing == row {
                            return Err(invalid());
                        }
                        order.push(json!(existing));
                        // Legacy detached values may mirror the row ID into block.id.
                        if spec < 4 && item["isDetached"] == true && item["block"]["id"] == existing
                        {
                            block["id"] = json!(row);
                        }
                    }
                    block
                }
                "number" => {
                    json!({"content":0,"isNotEmpty":false,"format":text(&key["numberFormat"]),"formattedContent":""})
                }
                "text" | "url" | "email" | "phone" => json!({"content":""}),
                _ => continue,
            };
            let mut cell = json!({"id":blocks::new_id(&self.0,&stamp)?,"keyID":key["id"],"blockID":row,
                "type":kind,"createdAt":now,"updatedAt":now,(kind):value});
            if kind == "block" {
                cell["isDetached"] = json!(true);
            }
            if field["values"].is_null() {
                field["values"] = json!([]);
            }
            field["values"]
                .as_array_mut()
                .ok_or_else(invalid)?
                .push(cell);
        }
        for view in doc["views"].as_array_mut().ok_or_else(invalid)? {
            let (layout, legacy) = if view["type"] == "table" {
                ("table", "rowIds")
            } else {
                ("gallery", "cardIds")
            };
            let mut ids = row_order(view).to_vec();
            if ids.is_empty() {
                ids.clone_from(&order);
            }
            if ids.iter().any(|v| !v.is_string() || v == &row) {
                return Err(invalid());
            }
            ids.push(json!(row));
            if spec < 3 || view[layout][legacy].is_array() {
                view[layout][legacy] = json!(ids);
            }
            if spec >= 3 || view["itemIds"].is_array() {
                view["itemIds"] = Value::Array(ids);
            }
        }
        self.write_table(id, revision, &doc)?;
        Ok(row)
    }
    fn write_table(&self, id: i64, revision: i64, doc: &Value) -> Result<()> {
        let bytes = serde_json::to_vec_pretty(doc).map_err(|_| invalid())?;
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
