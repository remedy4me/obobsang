use obobsang::{Draft, Error, Store, blocks::Edit};
use serde_json::json;
fn note() -> (Store, i64) {
    let s = Store::open(":memory:").unwrap();
    let id = s
        .create(
            1,
            Draft {
                title: "测试".into(),
                body: "alpha\n\nbeta".into(),
            },
        )
        .unwrap();
    (s, id)
}
#[test]
fn ids_and_history_survive_operations() {
    let (s, id) = note();
    let before = s.document(id, 1).unwrap();
    assert_eq!(s.document(id, 1).unwrap(), before);
    s.edit(
        id,
        1,
        vec![
            Edit::Text {
                path: vec![1, 0],
                text: "工作空间".into(),
            },
            Edit::Heading { index: 1, level: 2 },
            Edit::Move { index: 1, to: 0 },
            Edit::Insert {
                index: 1,
                text: "third".into(),
                level: 0,
            },
        ],
    )
    .unwrap();
    let after = s.document(id, 2).unwrap();
    assert_eq!(after["Children"][0]["ID"], before["Children"][1]["ID"]);
    assert_eq!(s.get(id).unwrap().body, "## 工作空间\n\nthird\n\nalpha");
    assert_eq!(s.list(None, false, "工作空", 0).unwrap().len(), 1);
    s.restore(id, 2, 1).unwrap();
    assert_eq!(s.document(id, 3).unwrap(), before);
    assert!(s.list(None, false, "工作空", 0).unwrap().is_empty());
    s.restore(id, 3, 2).unwrap();
    assert_eq!(s.document(id, 4).unwrap(), after);
}
#[test]
fn refused_batches_do_not_partially_edit() {
    let (s, id) = note();
    let before = s.document(id, 1).unwrap();
    assert!(
        s.edit(
            id,
            1,
            vec![Edit::Delete { index: 1 }, Edit::Move { index: 0, to: 99 }]
        )
        .is_err()
    );
    assert_eq!(before, s.document(id, 1).unwrap());
    assert!(s.history(id).unwrap().is_empty());
    s.trash(id, 1, true).unwrap();
    assert!(matches!(
        s.edit(id, 1, vec![Edit::Delete { index: 0 }]),
        Err(Error::Conflict)
    ));
    assert!(matches!(
        s.edit(id, 2, vec![Edit::Delete { index: 0 }]),
        Err(Error::Conflict)
    ));
}
#[test]
fn imported_metadata_and_reference_index() {
    let (mut s, other) = note();
    let target = s.document(other, 1).unwrap()["Children"][0]["ID"]
        .as_str()
        .unwrap()
        .to_string();
    let raw = json!({"Type":"NodeDocument","Spec":"5","ID":"test","Properties":{"title":"测试","icon":"abcdef"},
   "Children":[{"Type":"NodeParagraph","ID":"p","Children":[{"Type":"NodeTextMark","TextMarkType":"strong","TextMarkTextContent":"abc"}]},
   {"Type":"NodeUnknown","Data":"custom","Properties":{"x":42}}]});
    let id = s.import(1, vec![raw.to_string()]).unwrap()[0];
    s.edit(
        id,
        1,
        vec![
            Edit::Text {
                path: vec![0, 0],
                text: "编辑".into(),
            },
            Edit::Reference {
                index: 0,
                target,
                label: "来源".into(),
            },
        ],
    )
    .unwrap();
    let doc = s.document(id, 2).unwrap();
    assert_eq!(doc["Children"][1], raw["Children"][1]);
    assert_eq!(doc["Properties"]["icon"], "abcdef");
    assert_eq!(doc["Children"][0]["Children"][0]["TextMarkType"], "strong");
    assert_eq!(s.original(id).unwrap(), raw.to_string());
    assert_eq!(s.links(other).unwrap()[0].id, id);
    s.restore(id, 2, 1).unwrap();
    assert!(s.links(other).unwrap().is_empty());
    assert_eq!(s.document(id, 3).unwrap(), raw);
}

#[test]
fn selection_formatting_tracks_utf16_and_preserves_block_identity() {
    let (s, id) = note();
    let before = s.document(id, 1).unwrap();
    let fmt = |index, start, end, kind: &str| Edit::Format {
        path: vec![0, index],
        start,
        end,
        style: kind.into(),
    };
    let text = || Edit::Text {
        path: vec![0, 0],
        text: "甲🌱乙丙".into(),
    };
    assert!(s.edit(id, 1, vec![text(), fmt(0, 2, 3, "strong")]).is_err());
    assert_eq!(before, s.document(id, 1).unwrap());
    s.edit(
        id,
        1,
        vec![text(), fmt(0, 1, 4, "strong"), fmt(1, 0, 2, "em")],
    )
    .unwrap();
    let doc = s.document(id, 2).unwrap();
    assert_eq!(doc["Children"][0]["ID"], before["Children"][0]["ID"]);
    let pieces = &doc["Children"][0]["Children"];
    assert_eq!(pieces[1]["TextMarkType"], "strong em");
    assert_eq!(pieces[1]["TextMarkTextContent"], "🌱");
    assert_eq!(pieces[2]["TextMarkTextContent"], "乙");
    assert_eq!(pieces[3]["Data"], "丙");
    s.edit(
        id,
        2,
        vec![
            fmt(1, 0, 2, "clear"),
            fmt(2, 0, 1, "strong"),
            Edit::Tag {
                index: 0,
                label: "保留".into(),
            },
        ],
    )
    .unwrap();
    assert_eq!(
        s.document(id, 3).unwrap()["Children"][0]["Children"][1]["Data"],
        "🌱"
    );
    assert!(s.edit(id, 3, vec![fmt(4, 0, 1, "em")]).is_err());
    assert_eq!(s.markers(None, true).unwrap()[0].label, "保留");
}
