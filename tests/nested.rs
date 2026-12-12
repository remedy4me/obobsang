use obobsang::{Error, Store, blocks::Edit};
use serde_json::{Value, json};

fn fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/nested.sy")).unwrap()
}
fn setup(doc: Value) -> (Store, i64) {
    let mut db = Store::open(":memory:").unwrap();
    let id = db.import(1, vec![doc.to_string()]).unwrap()[0];
    (db, id)
}
fn split(path: &[usize], offset: usize) -> Edit {
    Edit::SplitNested {
        path: path.to_vec(),
        offset,
    }
}
fn join(path: &[usize]) -> Edit {
    Edit::JoinNested {
        path: path.to_vec(),
    }
}
fn mark(first: &[usize], last: &[usize]) -> Edit {
    Edit::FormatBlocks {
        first: first.to_vec(),
        start: 0,
        last: last.to_vec(),
        end: 1,
        style: "mark".into(),
    }
}
fn at<'a>(mut root: &'a Value, path: &[usize]) -> &'a Value {
    for &i in path {
        root = &root["Children"][i];
    }
    root
}
fn rollback(db: &Store, id: i64, edit: Edit) {
    let before = db.document(id, 1).unwrap();
    let change = Edit::Bookmark {
        index: None,
        label: "rollback".into(),
    };
    assert!(db.edit(id, 1, vec![change, edit]).is_err());
    assert_eq!(db.document(id, 1).unwrap(), before);
    assert!(db.history(id).unwrap().is_empty());
}

#[test]
fn task_and_numbered_descendants_keep_markers_identity_and_scope() {
    let mut doc = fixture();
    doc["Children"][0]["Children"][0]["Children"][1]["future"] = json!({"x":42});
    let (db, id) = setup(doc);
    let before = db.document(id, 1).unwrap();
    let original = db.original(id).unwrap();
    rollback(&db, id, split(&[0, 0, 1, 0], 2));
    let change = Edit::Text {
        path: vec![0, 0, 1, 0],
        text: "甲🌱乙丙".into(),
    };
    let batch = vec![
        change,
        split(&[0, 0, 1, 0], 3),
        split(&[0, 0, 4, 0, 0, 0], 2),
    ];
    assert_eq!(db.edit(id, 1, batch).unwrap(), 2);
    let after = db.document(id, 2).unwrap();
    let now = &after["Properties"]["updated"];
    assert_eq!(now.as_str().unwrap().len(), 14);
    for path in [
        &[0][..],
        &[0, 0],
        &[0, 0, 1],
        &[0, 0, 4],
        &[0, 0, 4, 0],
        &[0, 0, 4, 0, 0],
    ] {
        assert_eq!(&at(&after, path)["Properties"]["updated"], now);
    }
    for path in [&[0, 0, 0][..], &[0, 1], &[1], &[2], &[3]] {
        assert_eq!(at(&before, path), at(&after, path));
    }
    assert_eq!(at(&after, &[0, 0])["Properties"]["custom-task"], "keep");
    assert_eq!(at(&after, &[0, 0, 1])["future"]["x"], 42);
    assert_eq!(at(&after, &[0, 0, 1])["ID"], at(&before, &[0, 0, 1])["ID"]);
    assert_eq!(at(&after, &[0, 0, 1, 0])["Data"], "甲🌱");
    assert_eq!(at(&after, &[0, 0, 2, 0])["Data"], "乙丙");
    assert_eq!(at(&after, &[0, 0, 3]), at(&before, &[0, 0, 2]));
    assert_eq!(at(&after, &[0, 0, 4, 0, 1, 0])["Data"], "条目");
    assert_eq!(
        at(&after, &[0, 0, 4, 0])["ListData"],
        at(&before, &[0, 0, 3, 0])["ListData"]
    );
    let fresh = at(&after, &[0, 0, 2])["ID"].as_str().unwrap();
    assert_eq!(db.resolve_block(id, fresh).unwrap(), Some(id));
    assert_eq!(
        at(&after, &[0, 0, 2])["Properties"],
        json!({"id":fresh,"updated":now})
    );
    assert_eq!(db.history(id).unwrap().len(), 1);
    assert!(matches!(
        db.edit(id, 1, vec![join(&[0, 0, 2])]),
        Err(Error::Conflict)
    ));
    db.edit(id, 2, vec![join(&[0, 0, 2]), join(&[0, 0, 3, 0, 1])])
        .unwrap();
    assert_eq!(db.resolve_block(id, fresh).unwrap(), None);
    db.restore(id, 3, 2).unwrap();
    assert_eq!(db.document(id, 4).unwrap(), after);
    db.restore(id, 4, 1).unwrap();
    assert_eq!(db.document(id, 5).unwrap(), before);
    assert_eq!(db.original(id).unwrap(), original);
    db.trash(id, 5, true).unwrap();
    assert!(matches!(
        db.edit(id, 6, vec![split(&[1, 1, 0], 0)]),
        Err(Error::Conflict)
    ));
}

#[test]
fn heading_split_and_rejoin_preserve_ial_entities_and_superblock_delimiters() {
    let mut doc = fixture();
    let heading = &mut doc["Children"][2]["Children"][2];
    let ial = json!({"Type":"NodeKramdownSpanIAL","Data":"{: style=\"color:red;\"}","future":7});
    let marker = json!({"Type":"NodeHeadingC8hMarker","Data":"## "});
    heading["Children"] = json!([marker,{"Type":"NodeTextMark","TextMarkType":"em","TextMarkTextContent":"A&amp;&#x1F331;尾","Properties":{"style":"color:red;"}},ial]);
    let (db, id) = setup(doc);
    let before = db.document(id, 1).unwrap();
    db.edit(id, 1, vec![split(&[2, 2, 1], 2)]).unwrap();
    let divided = db.document(id, 2).unwrap();
    assert_eq!(at(&divided, &[2, 2, 1])["TextMarkTextContent"], "A&amp;");
    assert_eq!(
        at(&divided, &[2, 3, 0])["TextMarkTextContent"],
        "&#x1F331;尾"
    );
    assert_eq!(at(&divided, &[2, 3, 1]), &ial);
    assert_eq!(at(&divided, &[2, 3])["Type"], "NodeParagraph");
    assert_eq!(at(&divided, &[2, 5]), at(&before, &[2, 4]));
    db.edit(id, 2, vec![join(&[2, 3])]).unwrap();
    let merged = db.document(id, 3).unwrap();
    for i in [0, 1, 3, 4] {
        assert_eq!(at(&merged, &[2, i]), at(&before, &[2, i]));
    }
    assert_eq!(at(&merged, &[2, 2])["HeadingLevel"], 2);
    assert_eq!(at(&merged, &[2, 2])["Properties"]["bookmark"], "保留标题");
    assert_eq!(at(&merged, &[2, 2, 0]), &marker);
    assert_eq!(at(&merged, &[2, 2, 2]), &ial);
    assert_eq!(at(&merged, &[2, 2, 4]), &ial);
}

#[test]
fn only_sibling_content_and_unreferenced_plain_wrappers_can_merge() {
    let (db, id) = setup(fixture());
    for action in [
        join(&[]),
        join(&[1]),
        join(&[1, 1]),
        join(&[0, 1, 1]),
        join(&[2, 2]),
        join(&[2, 4]),
        join(&[0, 0, usize::MAX]),
        split(&[0, 0, 0], 0),
        split(&[0, 0, 1], 0),
        split(&[1, 0], 0),
        split(&[3, 0], 0),
        split(&[0; 65], 0),
        mark(&[0, 0, 1, 0], &[0, 1, 1, 0]),
        mark(&[1, 1, 0], &[2, 3, 0]),
        mark(&[0, 0, 1, 0], &[0, 0, 3, 0]),
    ] {
        rollback(&db, id, action);
    }
    let failure = db.edit(id, 1, vec![split(&[2, 2, 0], 2), join(&[1, 2])]);
    assert!(matches!(failure,Err(Error::Invalid(s)) if s.contains("引用")));
    assert!(db.history(id).unwrap().is_empty());
    // A surviving reference stops the merge, but the final tree is decisive.
    db.edit(id, 1, vec![join(&[1, 2]), Edit::Delete { index: 3 }])
        .unwrap();
    assert_eq!(at(&db.document(id, 2).unwrap(), &[1, 1, 1])["Data"], "中段");
    for key in ["bookmark", "style", "custom-future"] {
        let mut doc = fixture();
        doc["Children"][0]["Children"][0]["Children"][2]["Properties"][key] = json!("keep");
        let (db, id) = setup(doc);
        rollback(&db, id, join(&[0, 0, 2]));
    }
}

#[test]
fn malformed_or_ambiguous_ancestry_is_rejected_before_writing() {
    for case in 0..8 {
        let mut doc = fixture();
        let nodes = &mut doc["Children"];
        match case {
            0 => nodes[0]["Children"][0]["Properties"]["id"] = json!("other"),
            1 => nodes[0]["Children"][0]["Children"][0]["Type"] = json!("NodeBlockquoteMarker"),
            2 => nodes[0]["Children"][0]["ListData"] = json!("broken"),
            3 => nodes[0]["Children"][0]["Properties"]["fold"] = json!("1"),
            4 => {
                nodes[0]["Children"][0]["Children"][1]["Children"][0]["future"] =
                    json!({"ID":"inner"})
            }
            5 => nodes[0]["Type"] = json!("NodeCallout"),
            6 => nodes[0]["Children"][1]["future"] = json!({"ID":nodes[0]["ID"]}),
            _ => {
                nodes[0]["Children"][0]["Children"][2] =
                    json!({"Type":"NodeKramdownBlockIAL","Data":"{: foo}"})
            }
        }
        let (db, id) = setup(doc);
        rollback(&db, id, split(&[0, 0, 1, 0], 1));
        rollback(&db, id, mark(&[0, 0, 1, 0], &[0, 0, 1, 0]));
    }
    let mut doc = fixture();
    doc["Children"][2]["Children"][4]["Type"] = json!("NodeParagraph");
    let (db, id) = setup(doc);
    rollback(&db, id, split(&[2, 2, 0], 1));
}

#[test]
fn empty_callout_and_marked_heading_use_real_child_indices() {
    let mut doc = fixture();
    doc["Children"][1] = json!({"Type":"NodeCallout","CalloutType":"TIP","ID":"tip","Children":[
        {"Type":"NodeParagraph","ID":"empty"},
        {"Type":"NodeHeading","ID":"header","HeadingLevel":3,"Children":[{"Type":"NodeHeadingC8hMarker","Data":"### "},{"Type":"NodeText","Data":"末"}]}
    ]});
    let (db, id) = setup(doc);
    let edits: Vec<Edit> = serde_json::from_value(json!([
        {"kind":"split_nested","path":[1,0],"offset":0},
        {"kind":"text","path":[1,1],"text":"头"},
        {"kind":"format_blocks","first":[1,1,0],"start":0,"last":[1,2,1],"end":1,"style":"strong"},
        {"kind":"join_nested","path":[1,1]}
    ]))
    .unwrap();
    db.edit(id, 1, edits).unwrap();
    let tree = db.document(id, 2).unwrap();
    assert_eq!(at(&tree, &[1, 0, 0])["TextMarkTextContent"], "头");
    assert_eq!(at(&tree, &[1, 1, 0])["Type"], "NodeHeadingC8hMarker");
    assert_eq!(at(&tree, &[1, 1, 1])["TextMarkType"], "strong");
    assert_eq!(at(&tree, &[1])["CalloutType"], "TIP");
}
