use obobsang::{Error, Store, blocks::Edit, live::Line};
use serde_json::{Value, json};

const FIXTURE: &str = include_str!("fixtures/outline.sy");
fn doc() -> Value {
    serde_json::from_str(FIXTURE).unwrap()
}
fn open(root: Value) -> (Store, i64) {
    let mut db = Store::open(":memory:").unwrap();
    let id = db.import(1, vec![root.to_string()]).unwrap()[0];
    (db, id)
}
fn edit(path: &[usize], action: &str) -> Edit {
    serde_json::from_value(json!({"kind":"outline","path":path,"change":{"action":action}}))
        .unwrap()
}
fn line(path: &[usize], text: &str) -> Line {
    let parts = if text.is_empty() {
        json!([])
    } else {
        json!([["NodeText", null, text]])
    };
    serde_json::from_value(json!({"path":path,"parts":parts})).unwrap()
}
fn strong(path: &[usize]) -> Line {
    serde_json::from_value(json!({"path":path,"id":"20261224000005-line005","parts":[["NodeTextMark","strong","中文🌱段"]]})).unwrap()
}

#[test]
fn nested_subtree_moves_without_changing_markers_ids_or_custom_attributes() {
    let before = doc();
    let (db, id) = open(before.clone());
    let down = || vec![edit(&[0, 1, 0], "indent"), edit(&[0, 1, 0], "indent")];
    let save = db
        .edit_live(
            id,
            1,
            down(),
            vec![strong(&[0, 0, 1, 0, 0]), line(&[0, 0, 1, 1, 0], "第三")],
        )
        .unwrap();
    let nested = db.document(id, save.revision).unwrap();
    let children = &nested["Children"][0]["Children"];
    assert_eq!(children.as_array().unwrap().len(), 1);
    let sub = &children[0]["Children"][1];
    let items = &sub["Children"];
    assert_eq!(items[0]["ListData"]["Num"], 1);
    assert_eq!(items[1]["ListData"]["Num"], 2);
    assert_eq!(items[0]["Properties"]["custom-safe"], "保留");
    assert_eq!(
        items[0]["Children"],
        before["Children"][0]["Children"][1]["Children"]
    );
    let v = db
        .edit_live(
            id,
            2,
            vec![edit(&[0, 0, 1, 0, 0], "outdent")],
            vec![strong(&[0, 1, 0]), line(&[0, 1, 1, 0, 0], "第三")],
        )
        .unwrap()
        .revision;
    let moved = db.document(id, v).unwrap();
    let two = &moved["Children"][0]["Children"][1];
    assert_eq!(two["Children"][1]["ID"], sub["ID"]);
    assert_eq!(
        two["ID"],
        moved["Children"][4]["Children"][0]["TextMarkBlockRefID"]
    );
    assert_eq!(two["ListData"]["Num"], 4);
    assert_eq!(two["ListData"]["Marker"], "NC4=");
    assert_eq!(two["Children"][1]["Children"][0]["ListData"]["Num"], 1);
    assert!(matches!(
        db.edit_live(id, 1, down(), vec![strong(&[0, 0, 1, 0, 0])]),
        Err(Error::Conflict)
    ));
    let back = db.restore(id, v, 1).unwrap();
    assert_eq!(db.document(id, back).unwrap(), before);
    db.trash(id, back, true).unwrap();
    assert!(matches!(
        db.edit_live(id, back, down(), vec![strong(&[0, 0, 1, 0, 0])]),
        Err(Error::Conflict)
    ));
}
#[test]
fn completed_tasks_split_into_unchecked_items_and_keep_an_independent_marker() {
    let (db, id) = open(doc());
    let batch = || {
        vec![
            Edit::SplitNested {
                path: vec![1, 0, 1, 0],
                offset: 1,
            },
            edit(&[1, 0, 2], "next"),
        ]
    };
    let second = |typ| {
        serde_json::from_value(json!({"path":[1,1,1],"parts":[["NodeText",null,"成"]],
 "scope":[["NodeList",null,3],["NodeListItem",null,typ]]}))
        .unwrap()
    };
    assert!(db.edit_live(id, 1, batch(), vec![second(0)]).is_err());
    assert!(db.history(id).unwrap().is_empty());
    let saved = db.edit_live(id, 1, batch(), vec![second(3)]).unwrap();
    let result = db.document(id, saved.revision).unwrap();
    let items = &result["Children"][1]["Children"];
    assert_eq!(items[0]["Children"][0]["TaskListItemMarker"], 88);
    assert_eq!(items[1]["Children"][0]["TaskListItemMarker"], 32);
    assert_eq!(items[1]["ListData"]["Checked"], false);
    assert_eq!(items[1]["ID"], saved.parents[0][1]);
    assert_eq!(
        items[1]["Children"][1]["ID"],
        saved.ids[0].as_ref().unwrap().as_str()
    );
    assert_eq!(items[2]["ID"], "20261224000011-line011");
    let v = db
        .edit(
            id,
            2,
            vec![Edit::ToggleTask {
                block: saved.parents[0][1].clone(),
                checked: true,
            }],
        )
        .unwrap();
    let toggled = db.document(id, v).unwrap();
    assert_eq!(
        toggled["Children"][1]["Children"][1]["Children"][0]["TaskListItemChecked"],
        true
    );
}
#[test]
fn quotes_and_lists_exit_without_replacing_the_paragraph() {
    let (db, id) = open(doc());
    let saved = db
        .edit_live(
            id,
            1,
            vec![edit(&[1, 1, 1], "outdent"), edit(&[3, 2], "exit_quote")],
            vec![line(&[2], "待办"), line(&[4], "")],
        )
        .unwrap();
    let doc = db.document(id, saved.revision).unwrap();
    assert_eq!(doc["Children"][2]["ID"], "20261224000012-line012");
    assert_eq!(doc["Children"][4]["ID"], "20261224000015-line015");
    assert_eq!(
        doc["Children"][3]["Children"][0]["Type"],
        "NodeBlockquoteMarker"
    );
    assert_eq!(doc["Children"][1]["Children"].as_array().unwrap().len(), 1);
}
#[test]
fn releasing_protected_or_referenced_wrappers_rolls_back_the_whole_draft() {
    for kind in [
        "bookmark",
        "custom",
        "external",
        "duplicated",
        "marker",
        "mixed",
    ] {
        let mut root = doc();
        let task = &mut root["Children"][1]["Children"][1];
        match kind {
            "bookmark" => task["Properties"]["bookmark"] = json!("保留"),
            "custom" => task["ListData"]["extra"] = json!(1),
            "marker" => task["Children"][0]["TaskListItemMarker"] = json!(45),
            "mixed" => task["ListData"]["Typ"] = json!(1),
            "duplicated" => task["ID"] = json!("20261224000012-line012"),
            _ => {}
        }
        let (mut db, id) = open(root.clone());
        if kind == "external" {
            let other = json!({"Type":"NodeDocument","Spec":"2","ID":"20261224000099-line099","Properties":{"title":"其他"},
 "Children":[{"Type":"NodeParagraph","ID":"20261224000098-line098","Children":[{"Type":"NodeTextMark","TextMarkType":"block-ref","TextMarkBlockRefID":"20261224000011-line011","TextMarkTextContent":"待办"}]}]});
            db.import(1, vec![other.to_string()]).unwrap();
        }
        let result = db.edit_live(
            id,
            1,
            vec![
                Edit::Text {
                    path: vec![1, 1, 1, 0],
                    text: "草稿".into(),
                },
                edit(&[1, 1, 1], "outdent"),
            ],
            vec![line(&[2], "草稿")],
        );
        assert!(result.is_err(), "{kind}");
        assert_eq!(db.document(id, 1).unwrap(), root);
        assert!(db.history(id).unwrap().is_empty());
    }
}
#[test]
fn invalid_paths_and_non_live_calls_do_not_mutate_the_tree() {
    let (db, id) = open(doc());
    for path in [
        &[][..],
        &[usize::MAX],
        &[0, 0, 0],
        &[0, 0],
        &[1, 0, 0],
        &[1, 0, 1, 0],
        &[2, 2],
        &[4],
    ] {
        assert!(
            db.edit_live(id, 1, vec![edit(path, "indent")], vec![line(&[3], "")])
                .is_err()
        );
    }
    assert!(db.edit(id, 1, vec![edit(&[0, 1, 0], "indent")]).is_err());
    assert_eq!(db.document(id, 1).unwrap(), doc());
}

#[test]
fn middle_item_break_restarts_numbering_and_preserves_both_sides() {
    let mut root = doc();
    let second = &mut root["Children"][0]["Children"][1];
    second["Properties"]
        .as_object_mut()
        .unwrap()
        .remove("custom-safe");
    second["Children"][0]["Children"] = json!([]);
    root["Children"][4]["Children"][0]["TextMarkBlockRefID"] = json!("20261224000005-line005");
    let (db, id) = open(root);
    let result = db
        .edit_live(
            id,
            1,
            vec![edit(&[0, 1, 0], "outdent")],
            vec![line(&[1], ""), line(&[2, 0, 0], "第三")],
        )
        .unwrap();
    let saved = db.document(id, result.revision).unwrap();
    let ch = &saved["Children"];
    assert_eq!(ch[0]["Children"][0]["ListData"]["Num"], 3);
    assert_eq!(ch[1]["ID"], "20261224000005-line005");
    assert_eq!(ch[2]["Children"][0]["ID"], "20261224000006-line006");
    assert_eq!(ch[2]["Children"][0]["ListData"]["Num"], 1);
    assert_eq!(ch[2]["Children"][0]["ListData"]["Marker"], "MS4=");
    assert_eq!(ch[6]["Children"][0]["TextMarkBlockRefID"], ch[1]["ID"]);
}

#[test]
fn middle_quote_exit_creates_one_new_marker_and_wrap_retains_inline_reference() {
    let mut root = doc();
    root["Children"][2]["Children"]
        .as_array_mut()
        .unwrap()
        .push(json!({"Type":"NodeParagraph",
        "ID":"20261224000020-line020","Children":[{"Type":"NodeText","Data":"下一行"}]}));
    let (db, id) = open(root);
    let wrap = serde_json::from_value(
        json!({"kind":"outline","path":[6],"change":{"action":"wrap","style":"quote"}}),
    )
    .unwrap();
    let result = db
        .edit_live(
            id,
            1,
            vec![edit(&[2, 2], "exit_quote"), wrap],
            vec![line(&[3], ""), line(&[4, 1], "下一行")],
        )
        .unwrap();
    let saved = db.document(id, result.revision).unwrap();
    let ch = &saved["Children"];
    for i in [2, 4, 6] {
        assert_eq!(ch[i]["Children"][0]["Type"], "NodeBlockquoteMarker");
    }
    assert_eq!(ch[6]["Children"][1], {
        let mut expected = doc()["Children"][4].take();
        expected["Properties"]["updated"] = ch[6]["Children"][1]["Properties"]["updated"].clone();
        expected
    });
}
