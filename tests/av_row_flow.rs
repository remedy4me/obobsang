use obobsang::{
    Error, Store,
    av::{CellEdit, RowChange, RowOperation},
};
use serde_json::{Value, json};
use std::{collections::HashMap, fs};

fn sample() -> Value {
    let rows = ["row-1", "row-2", "row-3"];
    let primary:Vec<_>=rows.iter().map(|row|json!({"id":format!("title-{row}"),"keyID":"title","blockID":row,"type":"block","isDetached":true,"block":{"content":row,"created":1,"updated":1}})).collect();
    let numbers:Vec<_>=rows.iter().zip([5,1,7]).map(|(row,n)|json!({"id":format!("num-{row}"),"keyID":"n","blockID":row,"type":"number","number":{"content":n,"isNotEmpty":true}})).collect();
    let columns = json!([{"id":"title","width":"130px"},{"id":"n"},{"id":"select","hidden":true},{"id":"date"},{"id":"flag"}]);
    json!({"id":"data","spec":17,"extension":{"keep":1},
        "keyValues":[{"key":{"id":"title","type":"block"},"values":primary},{"key":{"id":"n","type":"number"},"values":numbers},
        {"key":{"id":"select","type":"select","options":[{"name":"A","color":"3"},{"name":"B","color":"4"}]}},
        {"key":{"id":"date","type":"date"}},{"key":{"id":"flag","type":"checkbox"}}],
        "views":[{"id":"v","type":"table","itemIds":rows,"table":{"columns":columns},"x":"KEEP"},
                 {"id":"g","type":"gallery","gallery":{"fields":columns},"itemIds":["row-3","row-2","row-1"]}]})
}

fn num(op: &str, n: i64) -> Value {
    json!({"column":"n","operator":op,"value":{"type":"number","number":{"content":n,"isNotEmpty":true}}})
}
fn tag() -> Value {
    json!({"column":"select","operator":"=","value":{"type":"select","mSelect":[{"content":"B","color":"4"}]}})
}
fn title() -> Value {
    json!({"column":"title","operator":"Contains","value":{"type":"block","block":{"content":"row-"}}})
}
fn edit(row: &str, column: &str, text: &str) -> CellEdit {
    CellEdit {
        row: row.into(),
        column: column.into(),
        text: text.into(),
    }
}
fn request(row: &str, operation: RowOperation) -> RowChange {
    RowChange {
        row: row.into(),
        view: "v".into(),
        operation,
        versions: Default::default(),
    }
}
struct Db {
    db: Store,
    book: i64,
    id: i64,
}
impl Db {
    fn new(doc: &Value) -> Self {
        Self::with_link(doc, None)
    }
    fn with_link(doc: &Value, extra: Option<Value>) -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::create_dir_all(root.join("book/.siyuan")).unwrap();
        fs::create_dir_all(root.join("storage/av")).unwrap();
        fs::write(root.join("book/.siyuan/conf.json"), r#"{"name":"Rows"}"#).unwrap();
        fs::write(root.join("storage/av/data.json"), doc.to_string()).unwrap();
        if let Some(other) = extra {
            fs::write(root.join("storage/av/foreign.json"), other.to_string()).unwrap();
        }
        let mut db = Store::open(":memory:").unwrap();
        let book = db.import_workspace(root).unwrap().books[0];
        let id = db
            .resources(book)
            .unwrap()
            .into_iter()
            .find(|f| f.path == "storage/av/data.json")
            .unwrap()
            .id;
        Self { db, id, book }
    }
    fn raw(&self, original: bool) -> Value {
        let tmp = tempfile::tempdir().unwrap();
        let out = tmp.path().join("export");
        if original {
            self.db.export_snapshot(self.book, &out).unwrap();
        } else {
            self.db.export_current(self.book, &out).unwrap();
        }
        serde_json::from_slice(&fs::read(out.join("storage/av/data.json")).unwrap()).unwrap()
    }
    fn append(&self, rev: i64, view: &str) -> obobsang::Result<String> {
        self.db
            .append_view_row(self.id, rev, view, "手填标题", None, &HashMap::new())
    }
    fn change(&self, rev: i64, req: RowChange) -> obobsang::Result<String> {
        let plan = self.db.preview_row_change(self.id, rev, req.clone())?;
        Ok(self.db.apply_row_change(self.id, rev, req, plan.token)?.row)
    }
}
fn value<'a>(doc: &'a Value, col: usize, row: &str) -> &'a Value {
    doc["keyValues"][col]["values"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["blockID"] == row)
        .unwrap()
}

#[test]
fn or_fallback_and_rollback_hidden_options_and_sibling_independence() {
    let mut doc = sample();
    let conflict = json!({"combination":"and","filters":[num(">",9),num("<",1)]});
    doc["views"][0]["filters"] = json!([{"combination":"or","filters":[conflict,
        {"combination":"and","filters":[num(">",4),tag(),{"column":"flag","operator":"Is true","value":{"type":"checkbox","checkbox":{"checked":true}}}]}]}]);
    doc["views"][1]["filters"] = json!([{"combination":"and","filters":[tag(),conflict]}]);
    let db = Db::new(&doc);
    assert!(db.db.table(db.id).unwrap().row_actions.add);
    let row = db.append(1, "v").unwrap();
    assert!(matches!(db.append(1, "v"), Err(Error::Conflict)));
    let hidden = db.append(2, "g").unwrap();
    let out = db.raw(false);
    assert_eq!(value(&out, 1, &row)["number"]["content"], 5.);
    assert_eq!(
        value(&out, 2, &row)["mSelect"],
        json!([{"content":"B","color":"4"}])
    );
    assert_eq!(value(&out, 4, &row)["checkbox"]["checked"], true);
    assert_eq!(value(&out, 1, &hidden)["number"]["isNotEmpty"], false);
    assert_eq!(out["keyValues"][2]["values"].as_array().unwrap().len(), 1);
    assert_eq!(db.db.table(db.id).unwrap().rows[0].id, row);
    assert!(db.db.gallery_view(db.id, "g").unwrap().rows.is_empty());
    for i in 0..2 {
        assert_eq!(out["views"][i]["filters"], doc["views"][i]["filters"]);
        assert_eq!(out["views"][i]["itemIds"][4], hidden);
    }
    assert_eq!(db.raw(true), doc);
}

#[test]
fn explicit_title_and_auto_dates_win_over_filter_defaults() {
    let mut doc = sample();
    doc["views"][0]["filters"] =
        json!([title(),{"column":"date","operator":"Is empty","value":{"type":"date"}}]);
    doc["keyValues"][3]["key"]["date"] = json!({"autoFillNow":true,"fillSpecificTime":true});
    let db = Db::new(&doc);
    let row = db.append(1, "v").unwrap();
    let out = db.raw(false);
    assert_eq!(value(&out, 0, &row)["block"]["content"], "手填标题");
    let date = value(&out, 3, &row);
    assert_eq!(date["createdAt"], date["date"]["content"]);
    assert_eq!(date["date"]["isNotTime"], false);
    assert_eq!(db.db.table(db.id).unwrap().rows.len(), 3);
    assert_eq!(db.db.gallery_view(db.id, "g").unwrap().rows.len(), 4);
}

#[test]
fn edits_validate_all_visible_rows_and_columns_before_hiding_a_row() {
    let mut doc = sample();
    doc["views"][0]["filters"] = json!([num(">", 2)]);
    let f = Db::new(&doc);
    let save = |rev, edits| {
        f.db.save_view_rows(f.id, rev, "v", edits, &Default::default())
    };
    for bad in [
        edit("row-2", "title", "hidden"),
        edit("row-1", "select", "[]"),
        edit("ghost", "n", "123"),
    ] {
        assert!(save(1, vec![edit("row-1", "title", "staged"), bad]).is_err());
    }
    assert_eq!(f.raw(false), doc);
    save(
        1,
        vec![edit("row-1", "n", "0"), edit("row-1", "title", "done")],
    )
    .unwrap();
    assert!(matches!(
        save(1, vec![edit("row-3", "title", "stale")]),
        Err(Error::Conflict)
    ));
    assert_eq!(f.db.table(f.id).unwrap().rows.len(), 1);
    assert!(save(2, vec![edit("row-1", "title", "hidden")]).is_err());
    assert_eq!(value(&f.raw(false), 0, "row-1")["block"]["content"], "done");
}

#[test]
fn move_preserves_hidden_order_copy_regenerates_ids_and_delete_requires_exact_preview() {
    use RowOperation::*;
    let mut doc = sample();
    doc["views"][0]["filters"] = json!([num(">", 2)]);
    let f = Db::new(&doc);
    for (row, after) in [("row-2", "row-3"), ("row-3", "row-2"), ("row-1", "row-1")] {
        assert!(
            f.change(
                1,
                request(
                    row,
                    Move {
                        after: after.into()
                    }
                )
            )
            .is_err()
        );
    }
    f.change(1, request("row-3", Move { after: "".into() }))
        .unwrap();
    let moved = f.raw(false);
    assert_eq!(
        moved["views"][0]["itemIds"],
        json!(["row-3", "row-1", "row-2"])
    );
    assert_eq!(moved["views"][1], doc["views"][1]);
    assert_eq!(moved["keyValues"], doc["keyValues"]);
    let new = f.change(2, request("row-1", Copy)).unwrap();
    let copied = f.raw(false);
    assert_eq!(copied["views"][0]["itemIds"][2], new);
    assert_eq!(copied["views"][1]["itemIds"][3], new);
    for i in 0..2 {
        assert_ne!(
            value(&copied, i, &new)["id"],
            value(&copied, i, "row-1")["id"]
        );
    }
    assert_eq!(value(&copied, 0, &new)["block"]["content"], "row-1");
    let req = request(&new, Remove);
    let plan = f.db.preview_row_change(f.id, 3, req.clone()).unwrap();
    assert_eq!((plan.cells, plan.views), (2, 2));
    assert!(
        f.db.apply_row_change(f.id, 3, request("row-1", Remove), plan.token)
            .is_err()
    );
    assert!(
        f.db.apply_row_change(f.id, 3, req.clone(), [0; 32])
            .is_err()
    );
    assert_eq!(f.raw(false), copied);
    f.db.apply_row_change(f.id, 3, req.clone(), plan.token)
        .unwrap();
    assert!(f.db.apply_row_change(f.id, 3, req, plan.token).is_err());
    assert_eq!(f.raw(false), moved);
    assert_eq!(f.raw(true), doc);
}

#[test]
fn protected_data_and_unknown_filters_reject_unsafe_operations_without_changes() {
    use RowOperation::*;
    for (pointer, v) in [
        ("/keyValues/0/values/0/isDetached", json!(false)),
        ("/keyValues/1/values/1/id", json!("title-row-1")),
        (
            "/keyValues/0/values/0/block",
            json!({"content":"a","id":"bound"}),
        ),
        (
            "/keyValues/0/values/0/block",
            json!({"content":"a","richBlockDOM":"<p>keep</p>"}),
        ),
        (
            "/keyValues/1/values/0/number",
            json!({"content":1,"isNotEmpty":true,"x":55}),
        ),
        ("/views/0/itemIds", json!(["row-1", "row-2", "row-1"])),
    ] {
        let mut doc = sample();
        *doc.pointer_mut(pointer).unwrap() = v;
        let f = Db::new(&doc);
        for op in [Copy, Remove] {
            assert!(f.change(1, request("row-1", op)).is_err());
        }
        assert_eq!(f.raw(false), doc);
    }
    for (name, data) in [
        ("filters", json!([{"column":"n","operator":"custom"}])),
        (
            "filters",
            json!([{"combination":"or","future":true,"filters":[num(">",1)]}]),
        ),
        ("itemIds", json!(["ghost"])),
    ] {
        let mut doc = sample();
        doc["views"][0][name] = data;
        let db = Db::new(&doc);
        assert!(db.append(1, "v").is_err());
        assert_eq!(db.raw(false), doc);
    }
}

#[test]
fn foreign_one_way_and_local_outgoing_edges_cannot_be_dropped() {
    let link = |target: &str, row: &str, other: &str| {
        json!({"key":{"id":"rel","type":"relation","relation":{"avID":target}},
        "values":[{"id":"linked","blockID":row,"keyID":"rel","type":"relation","relation":{"blockIDs":[other]}}]})
    };
    let mut doc = sample();
    let f = Db::with_link(
        &doc,
        Some(json!({"id":"foreign","keyValues":[link("data","outer","row-1")]})),
    );
    assert!(f.change(1, request("row-1", RowOperation::Remove)).is_err());
    assert_eq!(f.raw(false), doc);
    doc["keyValues"]
        .as_array_mut()
        .unwrap()
        .push(link("foreign", "row-1", "outer"));
    let f = Db::new(&doc);
    for op in [RowOperation::Copy, RowOperation::Remove] {
        assert!(f.change(1, request("row-1", op)).is_err());
    }
    assert_eq!(f.raw(false), doc);
}

#[test]
#[ignore = "requires original guide files"]
fn append_and_edit_in_real_guide_tables() {
    let mut db = Store::open(":memory:").unwrap();
    let root = std::path::Path::new("../siyuanVIP/app/guide/20210808180117-czj9bvb")
        .canonicalize()
        .unwrap();
    let book = db.import_workspace(&root).unwrap().books[0];
    for suffix in ["20240208155809-en6nazm.json", "20240208155918-uylgwbj.json"] {
        let id = db
            .resources(book)
            .unwrap()
            .into_iter()
            .find(|r| r.path.ends_with(suffix))
            .unwrap()
            .id;
        let view = db.add_table_view(id, 1, "新增测试").unwrap();
        let t = db.table_view(id, &view).unwrap();
        assert!(t.row_actions.add, "{suffix}");
        let primary = t.columns.iter().find(|c| c.kind == "block").unwrap();
        let row = db
            .append_view_row(id, 2, &view, "新增行", None, &HashMap::new())
            .unwrap();
        db.save_view_rows(
            id,
            3,
            &view,
            vec![edit(&row, &primary.id, "修改行")],
            &HashMap::new(),
        )
        .unwrap();
        assert_eq!(
            db.table_view(id, &view).unwrap().rows.len(),
            t.rows.len() + 1
        );
    }
}

#[test]
fn sparse_orders_legacy_storage_and_broken_defaults_are_not_overwritten() {
    let mut doc = sample();
    doc["views"][0]["itemIds"] = json!(["row-2"]);
    doc["views"][0]["table"]["rowIds"] = json!(["row-2"]);
    let db = Db::new(&doc);
    let row = db.append(1, "v").unwrap();
    let after = db.raw(false);
    assert_eq!(
        after["views"][0]["itemIds"],
        json!(["row-2", "row-1", "row-3", row])
    );
    assert_eq!(
        after["views"][0]["table"]["rowIds"],
        after["views"][0]["itemIds"]
    );
    let db = Db::new(&doc);
    db.change(1, request("row-1", RowOperation::Remove))
        .unwrap();
    assert_eq!(db.raw(false)["views"][0], doc["views"][0]);
    for malformed in [
        json!({"autoFillNow":"true"}),
        json!({"fillSpecificTime":2}),
        json!({"autofillnow":true}),
    ] {
        doc["keyValues"][3]["key"]["date"] = malformed;
        let db = Db::new(&doc);
        assert!(db.append(1, "v").is_err());
        assert_eq!(db.raw(false), doc);
    }
}
