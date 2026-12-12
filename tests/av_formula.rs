use obobsang::{
    Error, Store,
    av::{CellEdit, FieldEdit, FormulaEdit, Placement, Table, VisualConfig},
};
use serde_json::{Value, json};
use std::fs;
use tempfile::tempdir;
const ROW: &str = "20260112090000-abcdefg";
const PATH: &str = "storage/av/a.json";

fn sample() -> Value {
    json!({"id":"a","spec":8,"name":"预算","extension":"keep",
    "keyValues":[
        {"key":{"id":"p","name":"项目","type":"block"},"values":[{"keyID":"p","id":"p1","type":"block","blockID":ROW,"isDetached":true,"block":{"content":"测试","created":1772000000000_i64,"updated":1772100000000_i64}}]},
        {"key":{"id":"price","name":"价格","type":"number","numberFormat":"","unknown":{"x":1}},"values":[{"id":"p2","keyID":"price","type":"number","blockID":ROW,"number":{"content":12.5,"isNotEmpty":true}}]},
        {"key":{"id":"quantity","name":"数 量","type":"number"},"values":[{"id":"q","type":"number","keyID":"quantity","blockID":ROW,"number":{"content":2,"isNotEmpty":true}}]},
        {"key":{"id":"tags","name":"标签","type":"mSelect","options":[{"name":"甲","color":"1"},{"name":"乙","color":"2"}]},"values":[{"id":"tag","keyID":"tags","type":"mSelect","blockID":ROW,"mSelect":[{"content":"乙","color":"2"},{"content":"甲","color":"1"}]}]},
        {"key":{"id":"ok","name":"完成","type":"checkbox"},"values":[{"id":"ok1","keyID":"ok","type":"checkbox","blockID":ROW,"checkbox":{"checked":true}}]},
        {"key":{"id":"due","name":"日期","type":"date"},"values":[]},
        {"key":{"id":"total","name":"总价","type":"template","template":".action{ printf \"%.2f\" (mulf .价格 (index . \"数 量\")) }"}},
        {"key":{"id":"note","name":"描述","type":"template","template":".action{ .项目 } .action{.总价} / .action{join \",\" .标签}"}}
    ],"views":[
        {"id":"v","type":"table","table":{"columns":[{"id":"p"},{"id":"price"},{"id":"quantity","hidden":true},{"id":"tags"},{"id":"ok"},{"id":"due"},{"id":"total"},{"id":"note"}]},"itemIds":[ROW]},
        {"id":"g","type":"gallery","gallery":{"fields":[{"id":"p"},{"id":"total"},{"id":"note"}]}}
    ]})
}
struct Db {
    db: Store,
    book: i64,
    id: i64,
}
fn open(doc: &Value) -> Db {
    let dir = tempdir().unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join("one/.siyuan")).unwrap();
    fs::write(root.join("one/.siyuan/conf.json"), br#"{"name":"local"}"#).unwrap();
    fs::create_dir_all(root.join("storage/av")).unwrap();
    fs::write(root.join(PATH), doc.to_string()).unwrap();
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(root).unwrap().books[0];
    let id = db
        .resources(book)
        .unwrap()
        .into_iter()
        .find(|f| f.path == PATH)
        .unwrap()
        .id;
    Db { db, book, id }
}
impl Db {
    fn read(&self) -> Table {
        self.db.table(self.id).unwrap()
    }
    fn value(&self, original: bool) -> Value {
        let tmp = tempdir().unwrap();
        let out = tmp.path().join("data");
        if original {
            self.db.export_snapshot(self.book, &out)
        } else {
            self.db.export_current(self.book, &out)
        }
        .unwrap();
        serde_json::from_slice(&fs::read(out.join(PATH)).unwrap()).unwrap()
    }
}
fn edit(field: &str, source: &str) -> FormulaEdit {
    FormulaEdit {
        field: (!field.is_empty()).then(|| field.into()),
        name: "新公式".into(),
        source: source.into(),
    }
}
fn col(t: &Table, id: &str) -> String {
    let index = t.columns.iter().position(|c| c.id == id).unwrap();
    t.rows[0].cells[index].text.clone()
}
#[test]
fn derived_values_recalculate_hidden_inputs_in_all_layouts_without_persisting() {
    let mut source = sample();
    source["keyValues"].as_array_mut().unwrap().swap(6, 7);
    let db = open(&source);
    let t = db.read();
    assert!(
        t.formulas.iter().all(|f| f.error.is_none()),
        "{:?}",
        t.formulas
    );
    assert_eq!(col(&t, "total"), "25.00");
    assert_eq!(col(&t, "note"), "测试 25.00 / 乙,甲");
    assert_eq!(
        col(&db.db.gallery_view(db.id, "g").unwrap(), "note"),
        col(&t, "note")
    );
    assert_eq!(db.value(false), source);
    let b = db
        .db
        .configure_visual(
            db.id,
            1,
            None,
            "看板",
            VisualConfig::Kanban {
                field: "tags".into(),
                new_field: None,
                hide_empty: false,
                width: 260,
                labels: false,
                fill: true,
                empty: false,
            },
        )
        .unwrap();
    assert_eq!(
        col(&db.db.visual_view(db.id, &b).unwrap(), "total"),
        "25.00"
    );
    db.db
        .save_table(
            db.id,
            2,
            vec![CellEdit {
                row: ROW.into(),
                column: "quantity".into(),
                text: "3".into(),
            }],
        )
        .unwrap();
    assert_eq!(
        col(&db.db.visual_view(db.id, &b).unwrap(), "note"),
        "测试 37.50 / 乙,甲"
    );
    assert_eq!(db.value(false)["keyValues"][6], source["keyValues"][6]);
    assert_eq!(db.value(true), source);
}
#[test]
fn preview_is_read_only_and_display_templates_do_not_change_dependencies() {
    let db = open(&sample());
    let source = ".action{.总价} / .action{(index .id_mod_raw \"price\").Number.Content} .action{if .完成_raw.Checkbox.Checked}OK.action{end}";
    let preview = db
        .db
        .preview_table_formula(db.id, 1, "v", edit("", source))
        .unwrap();
    assert_eq!(preview.samples, [("测试".into(), "25.00 / 12.5 OK".into())]);
    assert_eq!(db.value(false), sample());
    let created = db
        .db
        .set_table_formula(db.id, 1, "v", edit("", source))
        .unwrap();
    assert_eq!(col(&db.read(), &created.id), preview.samples[0].1);
    assert!(matches!(
        db.db.set_table_formula(db.id, 1, "v", edit("price", "abc")),
        Err(Error::Conflict)
    ));
    db.db
        .set_table_formula(
            db.id,
            2,
            "v",
            edit("price", "¥.action{printf \"%.2f\" .价格}"),
        )
        .unwrap();
    let t = db.read();
    assert_eq!(col(&t, "price"), "¥12.50");
    assert_eq!(t.rows[0].cells[1].stored.as_deref(), Some("12.5"));
    assert_eq!(col(&t, "total"), "25.00");
    assert_eq!(
        db.value(false)["keyValues"][1]["values"],
        sample()["keyValues"][1]["values"]
    );
    db.db
        .set_table_formula(db.id, 3, "v", edit("price", ""))
        .unwrap();
    assert_eq!(db.value(false)["keyValues"][1], sample()["keyValues"][1]);
    assert_eq!(db.value(true), sample());
}
#[test]
fn invalid_unsafe_cyclic_or_expensive_templates_are_atomic() {
    let db = open(&sample());
    for source in [
        ".action{.总价}",
        ".action{.描述}",
        ".action{ index .id_mod \"note\" }",
        ".action{.不存在}",
        ".action{ index .id_mod .项目 }",
        ".action{ .价格_raw.Other }",
        ".action{ .项目_raw.Block.Unknown }",
        ".action{ $v := .项目 }.action{ if false }.action{ $v.Unknown }.action{end}",
        ".action{ if false }.action{ (print .项目).Unknown }.action{end}",
        ".action{ if false }.action{ statBlock .id }.action{ end }",
        ".action{ getHPathByID .id }",
        ".action{ querySQL \"select 1\" }",
        ".action{ httpGet \"https://example.invalid/\" }",
        ".action{ env \"HOME\" }",
        ".action{ call .项目 }",
        ".action{ exec \"echo\" }",
        ".action{ readFile \"x\" }",
        ".action{ ai .项目 }",
        ".action{ if .完成 }",
        ".action{ divf .价格 0 }",
        ".action{range until 1000}.action{range until 1000}x.action{end}.action{end}",
        ".action{repeat 65536 \"ab\"}",
        &"x".repeat(32769),
    ] {
        assert!(
            db.db
                .set_table_formula(db.id, 1, "v", edit("total", source))
                .is_err(),
            "{source}"
        );
    }
    assert_eq!(db.read().revision, 1);
    assert_eq!(db.value(false), sample());
}
#[test]
fn unsupported_columns_are_isolated_and_broken_dependencies_diagnosed() {
    let mut doc = sample();
    doc["keyValues"][6]["key"]["template"] = json!(".action{ .描述 }");
    let db = open(&doc);
    assert!(
        db.read()
            .formulas
            .iter()
            .all(|f| f.error.unwrap().contains("循环"))
    );
    assert_eq!(col(&db.read(), "p"), "测试");
    db.db
        .set_table_formula(
            db.id,
            1,
            "v",
            edit("total", ".action{index .id_mod \"price\"}"),
        )
        .unwrap();
    assert_eq!(col(&db.read(), "note"), "测试 12.5 / 乙,甲");
    let mut doc = sample();
    doc["keyValues"][1]["key"]["name"] = json!("项目");
    let db = open(&doc);
    assert!(
        db.read()
            .formulas
            .iter()
            .any(|f| f.error.unwrap_or("").contains("歧义"))
    );
}
#[test]
fn rendered_dates_use_local_civil_time_and_dont_edit_the_source() {
    let db = open(&sample());
    let c = db
        .db
        .configure_visual(
            db.id,
            1,
            None,
            "日期",
            VisualConfig::Calendar {
                date: "due".into(),
                new_field: None,
                color: "".into(),
                week_start: 1,
                row_limit: 0,
                labels: false,
            },
        )
        .unwrap();
    db.db
        .set_table_formula(
            db.id,
            2,
            "v",
            edit("due", ".action{date \"2006-01-02\" .created} 09:15"),
        )
        .unwrap();
    let visual = db.db.visual_view(db.id, &c).unwrap().visual.unwrap();
    assert!(visual.calendar.unwrap().computed);
    assert!(!visual.can_add && !visual.items[ROW].date_editable);
    let date = visual.items[ROW].date.unwrap();
    assert!(!date.date_only);
    let local = chrono::DateTime::from_timestamp_millis(date.start.unwrap())
        .unwrap()
        .with_timezone(&chrono::Local);
    assert_eq!(
        local.format("%Y-%m-%d %H:%M").to_string(),
        "2026-01-12 09:15"
    );
    assert_eq!(db.value(false)["keyValues"][5]["values"], json!([]));
}
#[test]
fn rename_guards_name_references_but_allows_stable_id_bindings() {
    let db = open(&sample());
    let layout = || FieldEdit::Layout {
        fields: db
            .read()
            .fields
            .into_iter()
            .map(|c| Placement {
                name: if c.id == "price" {
                    "单价".into()
                } else {
                    c.name
                },
                id: c.id,
                hidden: c.hidden,
            })
            .collect(),
    };
    assert!(db.db.edit_table_fields(db.id, 1, "v", layout()).is_err());
    db.db
        .set_table_formula(
            db.id,
            1,
            "v",
            edit("total", ".action{index .id_mod \"price\"}"),
        )
        .unwrap();
    db.db.edit_table_fields(db.id, 2, "v", layout()).unwrap();
    assert_eq!(col(&db.read(), "total"), "12.5");
}
#[test]
#[ignore = "requires SiYuan original Chinese guide"]
fn real_guide_bill_sum_without_dumping_the_entire_record() {
    let root = std::path::Path::new("../siyuanVIP/app/guide/20210808180117-czj9bvb")
        .canonicalize()
        .unwrap();
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(&root).unwrap().books[0];
    let file = db
        .resources(book)
        .unwrap()
        .into_iter()
        .find(|f| f.path.ends_with("20240208163918-rxu3llx.json"))
        .unwrap();
    let t = db.table(file.id).unwrap();
    let index = |name: &str| t.columns.iter().position(|c| c.name == name).unwrap();
    for row in t.rows {
        let value = |name: &str| row.cells[index(name)].text.parse::<f64>().unwrap();
        assert_eq!(value("模板"), value("餐饮") + value("服装"));
    }
    assert_eq!(t.formulas.iter().filter(|f| f.error.is_some()).count(), 1);
}

#[test]
fn downstream_formula_failure_is_atomic_even_when_source_is_valid() {
    let mut doc = sample();
    doc["keyValues"][7]["key"]["template"] = json!(".action{divf 100 .总价}");
    let db = open(&doc);
    assert_eq!(col(&db.read(), "note"), "4");
    let err = db
        .db
        .preview_table_formula(db.id, 1, "v", edit("total", "0"))
        .unwrap_err();
    assert!(err.to_string().contains("依赖字段"));
    assert!(
        db.db
            .set_table_formula(db.id, 1, "v", edit("total", "0"))
            .is_err()
    );
    assert_eq!(db.value(false), doc);
    assert_eq!(db.read().revision, 1);
}

#[test]
fn gallery_sort_distinguishes_stored_numbers_from_display_template_values() {
    let mut doc = sample();
    let row = "20260112090000-other01";
    doc["keyValues"][0]["values"].as_array_mut().unwrap().push(json!({"keyID":"p","id":"pp","type":"block","blockID":row,"isDetached":true,"block":{"content":"其他"}}));
    doc["keyValues"][1]["values"].as_array_mut().unwrap().push(json!({"keyID":"price","id":"p3","type":"number","blockID":row,"number":{"content":2,"isNotEmpty":true}}));
    doc["keyValues"][1]["key"]["renderTemplate"] =
        json!(".action{if gt .价格 10.0}A.action{else}Z.action{end}");
    doc["views"][1]["sorts"] = json!([{"column":"price","order":"ASC"}]);
    let first = |doc: &Value| {
        let db = open(doc);
        let gallery = db.db.gallery_view(db.id, "g").unwrap();
        assert!(
            gallery.formulas.iter().all(|f| f.error.is_none()),
            "{:?}",
            gallery.formulas
        );
        gallery.rows[0].id.clone()
    };
    assert_eq!(first(&doc), row);
    doc["views"][1]["sorts"][0]["valueSource"] = json!("rendered");
    assert_eq!(first(&doc), ROW);
}

#[test]
fn unsupported_source_is_preserved_and_locked_when_too_large_to_display() {
    let mut doc = sample();
    doc["keyValues"][7]["key"]["template"] = json!("a".repeat(32769));
    let db = open(&doc);
    let table = db.read();
    let status = table.formulas.iter().find(|f| f.id == "note").unwrap();
    assert!(status.locked && status.error.is_some() && status.source.is_empty());
    assert!(
        db.db
            .set_table_formula(db.id, 1, "v", edit("note", "replace"))
            .is_err()
    );
    db.db
        .set_table_formula(db.id, 1, "v", edit("total", "1"))
        .unwrap();
    assert_eq!(db.value(false)["keyValues"][7], doc["keyValues"][7]);
}

#[test]
fn native_sprig_decimal_folding_and_negative_rounding() {
    let db = open(&sample());
    let source = ".action{addf 0.1 0.2} .action{mulf 0.14 0.2} .action{divf 1 6} .action{round -1.23 1} .action{subf 1.1 1 0.1} .action{divf 1 -6}";
    let p = db
        .db
        .preview_table_formula(db.id, 1, "v", edit("", source))
        .unwrap();
    assert_eq!(
        p.samples[0].1,
        "0.3 0.028 0.1666666666666667 -1.3 0 -0.1666666666666667"
    );
    assert!(
        db.db
            .preview_table_formula(db.id, 1, "v", edit("", ".action{mulf 1e30 1e30}"))
            .is_err()
    );
}

#[test]
fn a_bad_row_does_not_remove_other_results() {
    let mut doc = sample();
    let row = "20260112090000-empty01";
    doc["keyValues"][0]["values"].as_array_mut().unwrap().push(json!({"keyID":"p","id":"pp","type":"block","blockID":row,"isDetached":true,"block":{"content":"其他"}}));
    doc["keyValues"][6]["key"]["template"] = json!(".action{divf 100 .价格}");
    let db = open(&doc);
    let table = db.read();
    assert_eq!(col(&table, "total"), "8");
    assert_eq!(col(&table, "note"), "测试 8 / 乙,甲");
    assert_eq!(table.rows[1].cells.last().unwrap().text, "⚠ 公式错误");
    assert!(table.formulas.iter().all(|status| status.error.is_some()));
    assert_eq!(db.value(false), doc);
}
