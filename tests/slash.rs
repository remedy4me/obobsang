use obobsang::{Error, Store, blocks::Edit, live::Line};
use serde_json::{Value, json};

const FIXTURE: &str = include_str!("fixtures/slash.sy");

fn fixture() -> Value {
    serde_json::from_str(FIXTURE).unwrap()
}
fn open(root: Value) -> (Store, i64) {
    let mut db = Store::open(":memory:").unwrap();
    let id = db.import(1, vec![root.to_string()]).unwrap()[0];
    (db, id)
}
fn edit(path: &[usize], command: Value) -> Edit {
    serde_json::from_value(json!({"kind":"slash","path":path,"command":command})).unwrap()
}
fn level(path: &[usize], n: u8) -> Edit {
    edit(path, json!({"action":"heading","level":n}))
}
fn insert(path: &[usize]) -> Edit {
    edit(path, json!({"action":"divider"}))
}
fn line(path: &[usize], n: u8, parts: Value) -> Line {
    serde_json::from_value(json!({"path":path,"level":n,"parts":parts})).unwrap()
}
fn text(path: &[usize], n: u8, data: &str) -> Line {
    line(path, n, json!([["NodeText", null, data]]))
}

#[test]
fn headings_preserve_identity_references_and_attributes_through_history() {
    let root = fixture();
    let (db, id) = open(root.clone());
    let saved = db
        .edit_live(
            id,
            1,
            vec![level(&[0], 6), level(&[5], 0), level(&[6, 1], 1)],
            vec![
                line(
                    &[0],
                    6,
                    json!([
                        ["NodeText", null, "保留"],
                        ["NodeTextMark", "strong", "格式"],
                        ["NodeTextMark", "block-ref", null]
                    ]),
                ),
                text(&[5], 0, "小结"),
                text(&[6, 1], 1, "末尾"),
            ],
        )
        .unwrap();
    assert!(saved.inserted.is_empty());
    let doc = db.document(id, saved.revision).unwrap();
    let first = &doc["Children"][0];
    assert_eq!(first["ID"], root["Children"][0]["ID"]);
    assert_eq!(first["Properties"]["custom-safe"], "保留");
    assert_eq!(first["Children"], root["Children"][0]["Children"]);
    assert_eq!(doc["Children"][5]["Type"], "NodeParagraph");
    assert!(doc["Children"][5].get("HeadingLevel").is_none());
    assert_eq!(
        doc["Children"][6]["Children"][0]["Type"],
        "NodeBlockquoteMarker"
    );
    assert_ne!(
        doc["Children"][6]["Properties"]["updated"],
        root["Children"][6]["Properties"]["updated"]
    );
    let old = db.restore(id, saved.revision, 1).unwrap();
    assert_eq!(db.document(id, old).unwrap(), root);
    let redo = db.restore(id, old, saved.revision).unwrap();
    assert_eq!(db.document(id, redo).unwrap(), doc);
}

#[test]
fn insertion_order_native_code_fences_math_and_subsequent_text_edits() {
    let (db, id) = open(fixture());
    let source = "x < 1 && y\r\n```\r\n🌱";
    let changes = || {
        vec![
            edit(
                &[1],
                json!({"action":"code","language":"rust","source":source}),
            ),
            edit(&[2], json!({"action":"math","source":"x < y \\le 3"})),
            insert(&[3]),
            insert(&[9, 1]),
            Edit::Text {
                path: vec![4, 0],
                text: "继续写".into(),
            },
        ]
    };
    let lines = || vec![text(&[4], 0, "继续写"), text(&[9, 2], 0, "末尾")];
    let saved = db.edit_live(id, 1, changes(), lines()).unwrap();
    assert!(matches!(
        db.edit_live(id, 1, changes(), lines()),
        Err(Error::Conflict)
    ));
    let doc = db.document(id, saved.revision).unwrap();
    let nodes = &doc["Children"];
    assert_eq!(saved.inserted.len(), 4);
    for (i, block) in [&nodes[1], &nodes[2], &nodes[3], &nodes[9]["Children"][1]]
        .iter()
        .enumerate()
    {
        assert_eq!(block["ID"], saved.inserted[i]);
        assert_eq!(block["Properties"]["id"], block["ID"]);
        assert_eq!(block["Properties"]["updated"].as_str().unwrap().len(), 14);
        assert!(
            obobsang::block_dom::render(block)
                .unwrap()
                .contains(&saved.inserted[i])
        );
        assert_eq!(db.resolve_block(id, &saved.inserted[i]).unwrap(), Some(id));
    }
    assert_eq!(nodes[1]["Children"][0]["Data"], "````");
    assert_eq!(
        nodes[1]["Children"][2]["Data"],
        source.replace("\r\n", "\n")
    );
    assert_eq!(nodes[2]["Children"][1]["Data"], "x < y \\le 3");
    assert_eq!(nodes[3]["Type"], "NodeThematicBreak");
    assert_eq!(nodes[4]["ID"], fixture()["Children"][1]["ID"]);
}

#[test]
fn old_heading_marker_must_be_canonical_and_not_own_attributes() {
    let heading = |marker: Value| {
        let mut root = fixture();
        root["Children"][5]["Children"]
            .as_array_mut()
            .unwrap()
            .insert(0, marker);
        open(root)
    };
    let (db, id) = heading(json!({"Type":"NodeHeadingC8hMarker","Data":"### "}));
    let saved = db
        .edit_live(
            id,
            1,
            vec![level(&[5], 2)],
            vec![line(
                &[5],
                2,
                json!([
                    ["NodeHeadingC8hMarker", null, null],
                    ["NodeText", null, "小结"]
                ]),
            )],
        )
        .unwrap();
    assert_eq!(
        db.document(id, saved.revision).unwrap()["Children"][5]["Children"][0]["Data"],
        "## "
    );
    db.edit_live(
        id,
        saved.revision,
        vec![level(&[5], 0)],
        vec![text(&[5], 0, "小结")],
    )
    .unwrap();
    for marker in [
        json!({"Type":"NodeHeadingC8hMarker","Data":"### ","custom-future":"保留"}),
        json!({"Type":"NodeHeadingC8hMarker","Data":"=="}),
    ] {
        let (db, id) = heading(marker);
        assert!(
            db.edit_live(id, 1, vec![level(&[5], 0)], vec![text(&[5], 0, "小结")])
                .is_err()
        );
        assert_eq!(db.get(id).unwrap().revision, 1);
    }
}

#[test]
fn reject_invalid_commands_and_stale_predictions_atomically() {
    let root = fixture();
    let (db, id) = open(root.clone());
    assert!(db.edit(id, 1, vec![insert(&[1])]).is_err());
    assert!(
        db.edit_live(id, 1, vec![insert(&[1])], vec![text(&[1], 0, "继续")])
            .is_err()
    );
    for bad in [
        level(&[1], 7),
        level(&[1], 0),
        insert(&[6, 0]),
        insert(&[8]),
        edit(&[1], json!({"action":"math","source":" "})),
        edit(&[1], json!({"action":"math","source":"x".repeat(32769)})),
        edit(
            &[1],
            json!({"action":"code","source":"a","language":"mermaid"}),
        ),
        edit(
            &[1],
            json!({"action":"code","source":"a","language":"<script>"}),
        ),
        edit(
            &[1],
            json!({"action":"code","source":"a\u{0000}","language":"python"}),
        ),
        edit(
            &[1],
            json!({"action":"code","source":"x".repeat(262145),"language":"rust"}),
        ),
    ] {
        let result = db.edit_live(
            id,
            1,
            vec![
                Edit::Text {
                    path: vec![2, 0],
                    text: "改写".into(),
                },
                bad,
            ],
            vec![text(&[2], 0, "改写")],
        );
        assert!(result.is_err());
    }
    assert!(
        serde_json::from_value::<Edit>(
            json!({"kind":"slash","path":[0],"command":{"action":"divider","id":"overridden"}})
        )
        .is_err()
    );
    assert_eq!(db.document(id, 1).unwrap(), root);
    assert!(db.history(id).unwrap().is_empty());
}

#[test]
fn folded_duplicate_and_attribute_bound_anchors_are_protected() {
    for mode in 0..4 {
        let mut root = fixture();
        match mode {
            0 => root["Children"][1]["Properties"]["heading-fold"] = json!("1"),
            1 => root["Children"][1]["Properties"]["fold"] = json!("1"),
            2 => root["Children"][2]["ID"] = root["Children"][1]["ID"].clone(),
            _ => root["Children"].as_array_mut().unwrap().insert(
                2,
                json!({"Type":"NodeKramdownBlockIAL","Data":"{: attr=1}"}),
            ),
        }
        let (db, id) = open(root.clone());
        assert!(
            db.edit_live(id, 1, vec![insert(&[1])], vec![text(&[2], 0, "继续")])
                .is_err()
        );
        assert_eq!(db.document(id, 1).unwrap(), root);
    }
}
