use obobsang::{Error, Store, blocks::Edit};
use serde_json::{Value, json};

fn sample() -> Value {
    let mut root: Value = serde_json::from_str(include_str!("fixtures/rich-table.sy")).unwrap();
    root["Children"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::from_str(include_str!("fixtures/table-spans.sy")).unwrap());
    root
}
fn open(root: Value) -> (Store, i64) {
    let mut db = Store::open(":memory:").unwrap();
    let id = db.import(1, vec![root.to_string()]).unwrap()[0];
    (db, id)
}
fn op(mut edit: Value) -> Edit {
    if edit.get("index").is_none() {
        edit["index"] = json!(2)
    }
    serde_json::from_value(json!({"kind":"table","edit":edit})).unwrap()
}
fn merge() -> Edit {
    op(json!({"kind":"merge","row":1,"column":0,"rows":2,"columns":2}))
}
fn source(index: usize, text: &str) -> Edit {
    op(json!({"kind":"fragment","index":1,"fragment":index,"row":1,"column":0,"text":text}))
}
fn body(doc: &Value) -> &Value {
    &doc["Children"][2]["Children"]
}
fn anchor(doc: &Value) -> &Value {
    &body(doc)[1]["Children"][0]
}
fn rich(doc: &Value) -> &Value {
    &doc["Children"][1]["Children"][1]["Children"][0]
}

#[test]
fn merged_anchor_survives_resizing_and_undo() {
    let (db, id) = open(sample());
    let original = db.original(id).unwrap();
    let rev = db.edit(id, 1, vec![merge()]).unwrap();
    let merged = db.document(id, rev).unwrap();
    let cell = anchor(&merged);
    assert_eq!(cell["Properties"]["rowspan"], "2");
    assert_eq!(cell["Properties"]["colspan"], "2");
    assert_eq!(cell["Children"][2]["Type"], "NodeBr");
    assert_eq!(cell["Children"][7]["TextMarkType"], "em");
    assert_eq!(
        body(&merged)[2]["Children"][1]["Properties"]["class"],
        "fn__none"
    );
    assert!(matches!(
        db.edit(id, 1, vec![merge()]),
        Err(Error::Conflict)
    ));
    let expanded = db
        .edit(
            id,
            rev,
            vec![
                op(json!({"kind":"insert_row","row":2})),
                op(json!({"kind":"insert_column","column":1})),
                op(json!({"kind":"align","column":1,"align":3})),
            ],
        )
        .unwrap();
    let expanded_doc = db.document(id, expanded).unwrap();
    assert_eq!(anchor(&expanded_doc)["Properties"]["rowspan"], "3");
    assert_eq!(anchor(&expanded_doc)["Properties"]["colspan"], "3");
    for r in 1..=3 {
        let middle = &body(&expanded_doc)[r]["Children"][1];
        assert_eq!(middle["Properties"]["class"], "fn__none");
        assert_eq!(middle["TableCellAlign"], 3);
    }
    let moved = db
        .edit(
            id,
            expanded,
            vec![
                op(json!({"kind":"delete_column","column":0})),
                op(json!({"kind":"delete_row","row":1})),
            ],
        )
        .unwrap();
    let moved_doc = db.document(id, moved).unwrap();
    assert_eq!(anchor(&moved_doc)["TableCellAlign"], 3);
    assert_eq!(anchor(&moved_doc)["Properties"], cell["Properties"]);
    assert_eq!(anchor(&moved_doc)["Children"], cell["Children"]);
    assert_eq!(
        moved_doc["Children"][2]["Properties"]["colgroup"],
        "|140px|"
    );
    let split = db
        .edit(
            id,
            moved,
            vec![
                op(json!({"kind":"split","row":1,"column":0})),
                op(json!({"kind":"cell","row":2,"column":1,"text":"新格"})),
            ],
        )
        .unwrap();
    let split_doc = db.document(id, split).unwrap();
    assert_eq!(anchor(&split_doc)["Children"], cell["Children"]);
    assert_eq!(
        anchor(&split_doc)["Properties"],
        json!({"style":"color: red;"})
    );
    assert_eq!(
        body(&split_doc)[2]["Children"][1]["Children"][0]["Data"],
        "新格"
    );
    let back = db.restore(id, split, rev).unwrap();
    assert_eq!(db.document(id, back).unwrap(), merged);
    assert_eq!(db.original(id).unwrap(), original);
    db.trash(id, back, true).unwrap();
    assert!(matches!(
        db.edit(id, back, vec![merge()]),
        Err(Error::Conflict)
    ));
}

#[test]
fn unsupported_geometry_and_hidden_edits_roll_back_the_batch() {
    let (db, id) = open(sample());
    let rev = db.edit(id, 1, vec![merge()]).unwrap();
    let before = db.document(id, rev).unwrap();
    for invalid in [
        json!({"kind":"merge","row":0,"column":0,"rows":2,"columns":3}),
        json!({"kind":"merge","row":1,"column":0,"rows":1,"columns":3}),
        json!({"kind":"merge","row":2,"column":1,"rows":2,"columns":2}),
        json!({"kind":"merge","row":1,"column":0,"rows":2,"columns":2}),
        json!({"kind":"merge","row":1,"column":0,"rows":usize::MAX,"columns":2}),
        json!({"kind":"split","row":1,"column":1}),
        json!({"kind":"cell","row":1,"column":1,"text":"hidden"}),
        json!({"kind":"cell","row":1,"column":0,"text":"flatten"}),
        json!({"kind":"fragment","row":1,"column":0,"fragment":2,"text":"break"}),
    ] {
        assert!(
            db.edit(
                id,
                rev,
                vec![
                    op(json!({"kind":"cell","row":1,"column":2,"text":"draft"})),
                    op(invalid)
                ]
            )
            .is_err()
        );
        assert_eq!(db.document(id, rev).unwrap(), before);
    }
    for props in [
        json!({"class":"extra fn__none"}),
        json!({"class":"fn__none","rowspan":"2"}),
        json!({}),
    ] {
        let mut malformed = before.clone();
        malformed["Children"][2]["Children"][2]["Children"][1]["Properties"] = props;
        let (db, id) = open(malformed);
        assert!(
            db.edit(
                id,
                1,
                vec![op(json!({"kind":"align","column":1,"align":1}))]
            )
            .is_err()
        );
    }
}

#[test]
fn header_merge_and_edge_insertions() {
    let (db, id) = open(sample());
    let rev = db
        .edit(
            id,
            1,
            vec![
                op(json!({"kind":"merge","row":0,"column":0,"rows":1,"columns":2})),
                merge(),
                op(json!({"kind":"insert_column","column":0})),
                op(json!({"kind":"insert_column","column":3})),
                op(json!({"kind":"insert_row","row":1})),
                op(json!({"kind":"insert_row","row":4})),
            ],
        )
        .unwrap();
    let updated = db.document(id, rev).unwrap();
    let rows = body(&updated);
    assert_eq!(
        rows[0]["Children"][0]["Children"][1]["Properties"]["colspan"],
        "2"
    );
    assert_eq!(rows[2]["Children"][1]["Properties"]["rowspan"], "2");
    assert_eq!(rows[2]["Children"][1]["Properties"]["colspan"], "2");
    assert!(rows[2]["Children"][3]["Properties"].is_null());
    let next = db
        .edit(
            id,
            rev,
            vec![
                op(json!({"kind":"merge","row":2,"column":1,"rows":2,"columns":3})),
                op(json!({"kind":"delete_column","column":2})),
                op(json!({"kind":"delete_row","row":3})),
            ],
        )
        .unwrap();
    let after = db.document(id, next).unwrap();
    assert!(body(&after)[0]["Children"][0]["Children"][1]["Properties"]["colspan"].is_null());
    assert!(body(&after)[2]["Children"][1]["Properties"]["rowspan"].is_null());
    assert_eq!(body(&after)[2]["Children"][1]["Properties"]["colspan"], "2");
}

#[test]
fn source_and_projection_change_together_without_regenerating_other_markup() {
    let (db, id) = open(sample());
    let display = db.display_document(id, 1).unwrap();
    assert_eq!(rich(&display)["_sourceFields"], json!([1, 4, 6]));
    let rev = db
        .edit(
            id,
            1,
            vec![
                source(1, "新🌱"),
                source(4, "另一项"),
                source(6, "引文"),
                op(json!({"kind":"fragment","row":1,"column":0,"fragment":1,"text":"& <📖>"})),
            ],
        )
        .unwrap();
    let data = db.document(id, rev).unwrap();
    let old = sample();
    let want = rich(&old)["TableCellRich"]["content"]
        .as_str()
        .unwrap()
        .replace("第一项", "新🌱")
        .replace("第二项", "另一项")
        .replace("引用", "引文");
    assert_eq!(rich(&data)["TableCellRich"]["content"], want);
    assert_eq!(rich(&data)["Children"][1]["TextMarkTextContent"], "新🌱");
    assert_eq!(rich(&data)["Children"][6]["Data"], "引文");
    assert_eq!(rich(&data)["Children"][8], rich(&old)["Children"][8]);
    assert!(rich(&data).get("_sourceFields").is_none());
    assert_eq!(
        anchor(&data)["Children"][1]["TextMarkTextContent"],
        "&amp; &lt;📖&gt;"
    );
    assert_eq!(
        anchor(&db.display_document(id, rev).unwrap())["Children"][1]["TextMarkTextContent"],
        "& <📖>"
    );
    let moved = db
        .edit(
            id,
            rev,
            vec![
                op(json!({"kind":"insert_row","index":1,"row":1})),
                op(json!({"kind":"insert_column","index":1,"column":0})),
            ],
        )
        .unwrap();
    let doc = db.document(id, moved).unwrap();
    assert_eq!(
        doc["Children"][1]["Children"][2]["Children"][1],
        *rich(&data)
    );
    assert!(
        db.edit(
            id,
            moved,
            vec![op(json!({"kind":"delete_row","index":1,"row":2}))]
        )
        .is_err()
    );
}

#[test]
fn refuse_ambiguous_source_edits_and_generic_projection_mutations() {
    let (db, id) = open(sample());
    for edit in [
        source(0, "prefix"),
        source(1, "**injection**"),
        source(1, " "),
        source(4, "A\nB"),
        source(6, "<script>"),
        source(8, "代码"),
        source(10, "公式"),
        op(json!({"kind":"cell","index":1,"row":1,"column":0,"text":"覆盖"})),
        Edit::Text {
            path: vec![1, 1, 0, 4],
            text: "伪造".into(),
        },
    ] {
        assert!(db.edit(id, 1, vec![merge(), edit]).is_err());
        assert_eq!(db.document(id, 1).unwrap(), sample());
    }
    let mut stale = sample();
    stale["Children"][1]["Children"][1]["Children"][0]["Children"][6]["Data"] = json!("过期");
    let (db, id) = open(stale);
    assert_eq!(
        rich(&db.display_document(id, 1).unwrap())["_sourceFields"],
        json!([])
    );
    assert!(db.edit(id, 1, vec![source(1, "新文本")]).is_err());
    assert!(db.history(id).unwrap().is_empty());
}

#[test]
fn cached_layout_after_text_and_alignment_still_contains_spans() {
    let (db, id) = open(sample());
    let rev = db
        .edit(
            id,
            1,
            vec![
                merge(),
                op(json!({"kind":"fragment","row":1,"column":0,"fragment":1,"text":"更新"})),
                op(json!({"kind":"align","column":0,"align":2})),
                op(json!({"kind":"insert_row","row":2})),
                op(json!({"kind":"cell","row":1,"column":2,"text":"更新旁列"})),
                op(json!({"kind":"split","row":1,"column":0})),
            ],
        )
        .unwrap();
    let updated = db.document(id, rev).unwrap();
    assert_eq!(
        anchor(&updated)["Children"][1]["TextMarkTextContent"],
        "更新"
    );
    assert_eq!(anchor(&updated)["TableCellAlign"], 2);
    assert!(body(&updated)[2]["Children"][1]["Properties"].is_null());
}

#[test]
fn rich_merge_requires_all_other_slots_empty() {
    let (db, id) = open(sample());
    let insert = || op(json!({"kind":"insert_column","index":1,"column":0}));
    let merge = || op(json!({"kind":"merge","index":1,"row":1,"column":0,"rows":1,"columns":2}));
    assert!(
        db.edit(
            id,
            1,
            vec![
                insert(),
                op(json!({"kind":"cell","index":1,"row":1,"column":0,"text":"已有内容"})),
                merge()
            ]
        )
        .is_err()
    );
    let rev = db
        .edit(id, 1, vec![insert(), merge(), source(1, "新项目")])
        .unwrap();
    let updated = db.document(id, rev).unwrap();
    assert_eq!(rich(&updated)["Properties"]["colspan"], "2");
    assert_eq!(
        rich(&updated)["Children"][1]["TextMarkTextContent"],
        "新项目"
    );
    let rev = db
        .edit(
            id,
            rev,
            vec![op(json!({"kind":"split","index":1,"row":1,"column":0}))],
        )
        .unwrap();
    let split = db.document(id, rev).unwrap();
    assert!(rich(&split)["Properties"].is_null());
    assert_eq!(
        rich(&split)["TableCellRich"],
        rich(&updated)["TableCellRich"]
    );
}

#[test]
fn native_blockdom_echoes_are_checked_before_changing_geometry() {
    let mut doc = sample();
    let cell = &mut doc["Children"][2]["Children"][1]["Children"][0];
    cell["Properties"] = json!({"style":"color: red; text-align: right;"});
    cell["TableCellAlign"] = json!(3);
    cell["Children"].as_array_mut().unwrap().insert(0,json!({"Type":"NodeKramdownSpanIAL","Data":r#"{: style="color: red; text-align: right;"}"#}));
    let (db, id) = open(doc.clone());
    let rev = db
        .edit(
            id,
            1,
            vec![merge(), op(json!({"kind":"align","column":0,"align":1}))],
        )
        .unwrap();
    let result = db.document(id, rev).unwrap();
    assert_eq!(anchor(&result)["Properties"]["style"], "color: red;");
    assert_eq!(anchor(&result)["TableCellAlign"], 1);
    assert_eq!(anchor(&result)["Children"][0]["Data"], "首格");
    for invalid in [
        r#"{: style="text-align: right;"}"#,
        r#"{: style="color: red; text-align: right;" class="fn__none"}"#,
        r#"{: style="color: red; text-align: right;" style="color: red; text-align: right;"}"#,
    ] {
        doc["Children"][2]["Children"][1]["Children"][0]["Children"][0]["Data"] = json!(invalid);
        let (db, id) = open(doc.clone());
        assert!(db.edit(id, 1, vec![merge()]).is_err());
        assert!(db.history(id).unwrap().is_empty());
    }
}
