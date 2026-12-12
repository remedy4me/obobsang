use obobsang::{
    Error, Store,
    av::{CellEdit, FieldEdit, OptionEdit, Placement, Table},
};
use serde_json::{Value, json};
use std::fs;
use tempfile::{TempDir, tempdir};

const INDEX: &str = "storage/av/relations.msgpack";

fn sample(id: &str) -> Value {
    json!({"id":id,"name":format!("库{id}"),"spec":8,"keyIDs":["n","p"],"ext":{"keep":"ok"},"keyValues":[
        {"key":{"id":"p","type":"block","name":"标题","icon":"icon","future":12},"values":[
            {"id":"cell","keyID":"p","blockID":"row","type":"block","block":{"content":id},"isDetached":true}]},
        {"key":{"id":"n","type":"number","name":"金额","numberFormat":"commas","desc":"说明"},"values":[
            {"id":"val","keyID":"n","blockID":"row","type":"number","number":{"content":12,"isNotEmpty":true}}]}],
        "views":[{"id":"v","type":"table","itemIds":["row"],"sorts":[{"column":"n","order":"DESC"}],
            "filters":[{"column":"n","operator":">","value":{"type":"number","number":{"content":10,"isNotEmpty":true}}}],
            "table":{"wrapField":true,"columns":[{"id":"p","width":"156px","pin":true},{"id":"n","hidden":true,"width":"185px","align":"right","future":{"keep":1}}]}},
            {"id":"g","type":"gallery","gallery":{"fields":[{"id":"n","fullRow":true},{"id":"p"}]}},
            {"id":"c","type":"calendar","calendar":{"columns":[{"id":"n"},{"id":"p"}]}},
            {"id":"l","type":"list","list":{"columns":[{"id":"p"}]}},
            {"id":"k","type":"kanban","kanban":{"fields":[{"id":"p"}]}}]})
}

fn fixture(a: &Value, index: Option<&[u8]>, single: bool) -> (Store, TempDir, i64, i64, i64) {
    let dir = tempdir().unwrap();
    let data = dir.path();
    fs::create_dir_all(data.join("book/.siyuan")).unwrap();
    fs::write(data.join("book/.siyuan/conf.json"), br#"{"name":"book"}"#).unwrap();
    let source = if single {
        data.join("book")
    } else {
        data.to_owned()
    };
    fs::create_dir_all(source.join("storage/av")).unwrap();
    fs::write(source.join("storage/av/a.json"), a.to_string()).unwrap();
    fs::write(source.join("storage/av/b.json"), sample("b").to_string()).unwrap();
    if let Some(index) = index {
        fs::write(source.join(INDEX), index).unwrap();
    }
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(&source).unwrap().books[0];
    let list = db.resources(book).unwrap();
    let file = |name: &str| list.iter().find(|r| r.path.ends_with(name)).unwrap().id;
    (db, dir, book, file("/a.json"), file("/b.json"))
}

fn current(db: &Store, book: i64) -> Value {
    let tmp = tempdir().unwrap();
    let out = tmp.path().join("data");
    db.export_current(book, &out).unwrap();
    serde_json::from_slice(&fs::read(out.join("storage/av/a.json")).unwrap()).unwrap()
}
fn places(t: &Table) -> Vec<Placement> {
    t.fields
        .iter()
        .map(|f| Placement {
            id: f.id.clone(),
            name: f.name.clone(),
            hidden: f.hidden,
        })
        .collect()
}
fn create(name: &str, kind: &str) -> FieldEdit {
    FieldEdit::Create {
        kind: kind.into(),
        name: name.into(),
    }
}
fn relation(target: &str, revision: i64, back: Option<&str>) -> FieldEdit {
    FieldEdit::Relation {
        name: "作品".into(),
        target: target.into(),
        target_revision: revision,
        back_name: back.map(str::to_owned),
    }
}
fn cell(key: &str, text: &str) -> CellEdit {
    CellEdit {
        column: key.into(),
        row: "row".into(),
        text: text.into(),
    }
}

#[test]
fn order_and_visibility_are_per_view_rename_is_global_and_preserves_layout() {
    let mut doc = sample("a");
    let (db, _dir, book, id, _) = fixture(&doc, None, false);
    let t = db.table(id).unwrap();
    assert_eq!(t.columns.len(), 1);
    let mut fields = places(&t);
    assert!(fields[1].hidden);
    fields[1].name = "  进价  ".into();
    fields[1].hidden = false;
    fields.swap(0, 1);
    db.edit_table_fields(id, 1, "v", FieldEdit::Layout { fields })
        .unwrap();
    doc["keyValues"][1]["key"]["name"] = json!("进价");
    doc["views"][0]["table"]["columns"][1]["hidden"] = json!(false);
    doc["views"][0]["table"]["columns"]
        .as_array_mut()
        .unwrap()
        .swap(0, 1);
    assert_eq!(current(&db, book), doc);
    let t = db.gallery_view(id, "g").unwrap();
    assert_eq!(t.columns[0].name, "进价");
    let mut fields = places(&t);
    fields[1].hidden = true;
    db.edit_table_fields(id, 2, "g", FieldEdit::Layout { fields })
        .unwrap();
    assert_eq!(db.gallery_view(id, "g").unwrap().columns.len(), 1);
    let t = db.table(id).unwrap();
    assert_eq!(t.columns.len(), 2);
    db.edit_table_fields(id, 3, "v", FieldEdit::Layout { fields: places(&t) })
        .unwrap();
    assert_eq!(db.table(id).unwrap().revision, 3);
    assert_eq!(db.table(id).unwrap().rows.len(), 1);
}

#[test]
fn sparse_columns_support_first_edit_in_existing_rows_and_keep_unknown_properties() {
    let doc = sample("a");
    let (db, _dir, book, id, _) = fixture(&doc, None, false);
    let mut edits = vec![];
    let mut rev = 1;
    let mut ids = vec![];
    for (kind, value) in [
        ("text", "备注"),
        ("number", "15.5"),
        ("checkbox", "true"),
        ("url", "https://example.org"),
        ("email", "a@example.org"),
        ("phone", "123"),
        (
            "date",
            r#"{"start":1767225600000,"end":null,"date_only":true}"#,
        ),
        ("select", r#"["甲"]"#),
        ("mSelect", r#"["甲"]"#),
    ] {
        let key = db
            .edit_table_fields(id, rev, "v", create(kind, kind))
            .unwrap()
            .unwrap();
        rev += 1;
        if matches!(kind, "select" | "mSelect") {
            db.edit_table_option(
                id,
                rev,
                &key,
                OptionEdit::Add {
                    name: "甲".into(),
                    color: "3".into(),
                    desc: "".into(),
                },
            )
            .unwrap();
            rev += 1;
        }
        assert!(
            db.table(id).unwrap().rows[0].cells.last().unwrap().editable,
            "{kind}"
        );
        edits.push(cell(&key, value));
        ids.push(key);
    }
    let before = current(&db, book);
    assert!(before["keyValues"][2].get("values").is_none());
    assert_eq!(before["views"][0]["table"]["columns"][2]["wrap"], true);
    assert_eq!(before["views"][1]["gallery"]["fields"][1]["id"], ids[0]);
    assert_eq!(before["views"][2]["calendar"]["columns"][1]["hidden"], true);
    assert_eq!(before["views"][3]["list"]["columns"][1]["hidden"], true);
    assert_eq!(before["views"][4]["kanban"]["fields"][1]["hidden"], false);
    assert_eq!(before["keyIDs"], doc["keyIDs"]);
    let mut bad = cell(&ids[0], "bad");
    bad.row = "ghost".into();
    assert!(db.save_table(id, rev, vec![bad]).is_err());
    assert!(
        db.save_table(id, rev, vec![cell(&ids[0], "bad"), cell(&ids[2], "yes")])
            .is_err()
    );
    assert_eq!(current(&db, book), before);
    db.save_table(id, rev, edits).unwrap();
    rev += 1;
    let after = current(&db, book);
    for k in 0..ids.len() {
        let value = &after["keyValues"][k + 2]["values"][0];
        assert_eq!(value["keyID"], ids[k]);
        assert_eq!(value["blockID"], "row");
        assert_eq!(value["id"].as_str().unwrap().len(), 22);
    }
    assert_eq!(db.table(id).unwrap().rows[0].cells[3].text, "☑");
    db.save_table(id, rev, vec![cell(&ids[2], "false"), cell(&ids[1], "")])
        .unwrap();
    assert_eq!(db.table(id).unwrap().rows[0].cells[3].text, "☐");
    let changed = current(&db, book);
    assert_eq!(
        changed["keyValues"][4]["values"][0]["id"],
        after["keyValues"][4]["values"][0]["id"]
    );
    assert_eq!(
        changed["keyValues"][3]["values"][0]["number"]["isNotEmpty"],
        false
    );
    assert_eq!(changed["keyValues"][0], doc["keyValues"][0]);
}

#[test]
fn relation_pair_reverse_index_and_rollup_follow_edits_without_polluting_snapshot() {
    let (db, dir, book, id, target) = fixture(&sample("a"), None, false);
    let opts = db.field_targets(id, 1, None).unwrap();
    assert_eq!(
        opts.iter().map(|o| o.id.as_str()).collect::<Vec<_>>(),
        ["a", "b"]
    );
    let link = db
        .edit_table_fields(id, 1, "v", relation("b", 1, Some("作者")))
        .unwrap()
        .unwrap();
    let fields = db.field_targets(id, 2, Some(&link)).unwrap();
    assert_eq!(fields[0].revision, 2);
    assert!(
        fields[0]
            .columns
            .iter()
            .any(|c| c.id == "n" && c.operators.contains(&"Sum"))
    );
    let sum = |r, op: &str| FieldEdit::Rollup {
        name: "价格合计".into(),
        relation: link.clone(),
        column: "n".into(),
        operator: op.into(),
        target_revision: r,
    };
    assert!(matches!(
        db.edit_table_fields(id, 2, "v", sum(1, "Sum")),
        Err(Error::Conflict)
    ));
    assert!(db.edit_table_fields(id, 2, "v", sum(2, "Latest")).is_err());
    let key = db
        .edit_table_fields(id, 2, "v", sum(2, "Sum"))
        .unwrap()
        .unwrap();
    db.set_table_relation(id, 3, &link, "row", 2, vec!["row".into()])
        .unwrap();
    let result = || {
        let t = db.table(id).unwrap();
        let i = t.columns.iter().position(|c| c.id == key).unwrap();
        t.rows[0].cells[i].text.clone()
    };
    assert_eq!(result(), "12");
    assert_eq!(
        db.table(target).unwrap().rows[0].cells.last().unwrap().text,
        "a"
    );
    db.save_table(target, 3, vec![cell("n", "18")]).unwrap();
    assert_eq!(result(), "18");
    let root = tempdir().unwrap();
    db.export_snapshot(book, &root.path().join("orig")).unwrap();
    db.export_current(book, &root.path().join("now")).unwrap();
    assert!(!root.path().join("orig").join(INDEX).exists());
    assert_eq!(
        fs::read(root.path().join("now").join(INDEX)).unwrap(),
        b"\x82\xa1b\x91\xa1a\xa1a\x91\xa1b"
    );
    assert!(
        !db.preview_local_sync(book, dir.path())
            .unwrap()
            .changes
            .iter()
            .any(|c| c.path == INDEX)
    );
    fs::write(dir.path().join(INDEX), [0x80]).unwrap();
    assert!(
        db.preview_local_sync(book, dir.path())
            .unwrap()
            .changes
            .iter()
            .any(|c| c.path == INDEX)
    );
}

#[test]
fn self_link_and_existing_index_are_preserved() {
    let original = b"\x81\xa1b\x91\xa1x";
    let (db, _dir, book, id, b) = fixture(&sample("a"), Some(original), false);
    db.edit_table_fields(id, 1, "g", relation("b", 1, None))
        .unwrap();
    assert_eq!(db.table(b).unwrap().revision, 1);
    let mut edit = relation("a", 2, Some("返回"));
    if let FieldEdit::Relation { name, .. } = &mut edit {
        *name = "自关联".into()
    }
    db.edit_table_fields(id, 2, "v", edit).unwrap();
    assert_eq!(db.table(id).unwrap().revision, 3);
    let tmp = tempdir().unwrap();
    db.export_snapshot(book, &tmp.path().join("orig")).unwrap();
    db.export_current(book, &tmp.path().join("now")).unwrap();
    assert_eq!(
        fs::read(tmp.path().join("orig").join(INDEX)).unwrap(),
        original
    );
    assert_eq!(
        fs::read(tmp.path().join("now").join(INDEX)).unwrap(),
        b"\x82\xa1b\x92\xa1x\xa1a\xa1a\x91\xa1a"
    );
}

#[test]
fn invalid_layout_or_state_cannot_change_another_view_or_the_target() {
    for (i, broken) in [
        json!([{"id":"n"},{"id":"n"}]),
        json!([{"id":"missing"}]),
        json!([{"id":"p","Hidden":true}]),
        json!("x"),
        json!([{"id":"p","hidden":"false"}]),
    ]
    .into_iter()
    .enumerate()
    {
        let mut doc = sample("a");
        doc["views"][1]["gallery"]["fields"] = broken;
        let (db, _d, book, id, _) = fixture(&doc, None, false);
        assert!(db.table(id).unwrap().fields.is_empty());
        assert!(
            db.edit_table_fields(id, 1, "v", create("金额2", "number"))
                .is_err(),
            "{i}"
        );
        assert_eq!(current(&db, book), doc);
    }
    let (db, _d, _book, id, target) = fixture(&sample("a"), None, false);
    for edit in [
        create("标题", "text"),
        create("  ", "text"),
        create("X", "block"),
        create("X", "rollup"),
        relation("b", 2, None),
        relation("x", 1, None),
        relation("b", 1, Some("标题")),
        relation("a", 1, Some("作品")),
    ] {
        assert!(db.edit_table_fields(id, 1, "v", edit).is_err());
    }
    for i in 0..4 {
        let mut fields = places(&db.table(id).unwrap());
        match i {
            0 => fields[0].hidden = true,
            1 => fields[1].id = "p".into(),
            2 => {
                fields.pop();
            }
            _ => fields[0].name = "金额".into(),
        }
        assert!(
            db.edit_table_fields(id, 1, "v", FieldEdit::Layout { fields })
                .is_err()
        );
    }
    assert!(
        db.edit_table_fields(id, 1, "fake", create("X", "text"))
            .is_err()
    );
    assert!(matches!(
        db.edit_table_fields(id, 2, "v", create("X", "text")),
        Err(Error::Conflict)
    ));
    assert_eq!(db.table(target).unwrap().revision, 1);
    assert_eq!(db.table(id).unwrap().revision, 1);
}

#[test]
fn corrupted_index_rolls_back_both_files_and_single_notebook_never_uses_global_index() {
    for (single, index) in [
        (false, Some(&b""[..])),
        (false, Some(&b"\x80trailing"[..])),
        (true, None),
    ] {
        let (db, _dir, book, id, target) = fixture(&sample("a"), index, single);
        if single {
            assert!(db.field_targets(id, 1, None).is_err())
        }
        assert!(
            db.edit_table_fields(id, 1, "v", relation("b", 1, Some("作者")))
                .is_err()
        );
        for file in [id, target] {
            assert_eq!(db.table(file).unwrap().revision, 1);
        }
        let out = tempdir().unwrap();
        db.export_current(book, &out.path().join("save")).unwrap();
        let path = out.path().join("save").join(INDEX);
        if let Some(index) = index {
            assert_eq!(fs::read(path).unwrap(), index)
        } else {
            assert!(!path.exists())
        }
    }
}

#[test]
#[ignore = "requires the original SiYuan guide"]
fn single_guide_supports_new_rollups_without_creating_global_resources() {
    let mut db = Store::open(":memory:").unwrap();
    let root = std::path::Path::new("../siyuanVIP/app/guide/20210808180117-czj9bvb")
        .canonicalize()
        .unwrap();
    let book = db.import_workspace(&root).unwrap().books[0];
    let id = db
        .resources(book)
        .unwrap()
        .iter()
        .find(|f| f.path.ends_with("20240208155809-en6nazm.json"))
        .unwrap()
        .id;
    let t = db.table(id).unwrap();
    assert!(db.field_targets(id, t.revision, None).is_err());
    let link = t.fields.iter().find(|f| f.kind == "relation").unwrap();
    let target = db
        .field_targets(id, t.revision, Some(&link.id))
        .unwrap()
        .remove(0);
    let title = target
        .columns
        .into_iter()
        .find(|f| f.kind == "block")
        .unwrap();
    db.edit_table_fields(
        id,
        t.revision,
        &t.view,
        FieldEdit::Rollup {
            name: "作品名".into(),
            relation: link.id.clone(),
            column: title.id,
            operator: "".into(),
            target_revision: target.revision,
        },
    )
    .unwrap();
    let updated = db.table(id).unwrap();
    assert!(
        updated
            .rows
            .iter()
            .any(|r| r.cells.last().unwrap().text.contains("三体"))
    );
    assert!(!db.resources(book).unwrap().iter().any(|f| f.path == INDEX));
}

#[test]
fn do_not_mask_an_aliased_value_or_a_hidden_automation() {
    let mut doc = sample("a");
    doc["keyValues"].as_array_mut().unwrap().push(json!({
        "key":{"id":"q","type":"checkbox","name":"完成"},
        "values":[{"id":"mark","type":"checkbox","blockID":"row","checkbox":{"checked":false,"Checked":true}}]
    }));
    doc["keyValues"].as_array_mut().unwrap().push(json!({
        "key":{"id":"body","type":"text","name":"说明"},"Values":[{"blockID":"row","type":"text","text":{"content":"已有内容"}}]
    }));
    doc["automations"] = json!({"Rules":[{"enabled":true}]});
    let (db, _dir, book, id, _) = fixture(&doc, None, false);
    let table = db.table(id).unwrap();
    assert!(table.fields.is_empty());
    assert!(!table.rows[0].cells[1].editable);
    assert!(!table.rows[0].cells[2].editable);
    assert!(db.save_table(id, 1, vec![cell("q", "true")]).is_err());
    assert!(db.save_table(id, 1, vec![cell("body", "覆写")]).is_err());
    assert!(
        db.edit_table_fields(id, 1, "v", create("新字段", "text"))
            .is_err()
    );
    assert_eq!(current(&db, book), doc);
}
