use obobsang::{Draft, Error, Store, blocks::Edit};
use serde_json::{Value, json};
use std::fs;

const ROOT: &str = "20261027000000-root001";
const LEFT: &str = "20261027000001-para001";
const RIGHT: &str = "20261027000002-para002";
const FROM: &str = "20261027000003-from001";

fn text(s: &str) -> Value {
    json!({"Type":"NodeText","Data":s})
}
fn para(id: &str, children: Value) -> Value {
    json!({"Type":"NodeParagraph","ID":id,"Properties":{"id":id,"updated":"20261027000000"},"Children":children})
}
fn link(target: &str) -> Value {
    json!({"Type":"NodeTextMark","TextMarkType":"block-ref","TextMarkBlockRefSubtype":"s","TextMarkBlockRefID":target,"TextMarkTextContent":"链接"})
}
fn doc(id: &str, children: Value) -> Value {
    json!({"Type":"NodeDocument","Spec":"2","ID":id,"Properties":{"title":"段落"},"Children":children})
}
fn setup(children: Value) -> (Store, i64) {
    let mut db = Store::open(":memory:").unwrap();
    let note = db.import(1, vec![doc(ROOT, children).to_string()]).unwrap()[0];
    (db, note)
}
fn split(path: &[usize], offset: usize) -> Edit {
    Edit::SplitBlock {
        path: path.to_vec(),
        offset,
    }
}
fn join(index: usize) -> Edit {
    Edit::JoinPrevious { index }
}
fn expect_rollback(db: &Store, note: i64, edits: Vec<Edit>) {
    let before = db.document(note, 1).unwrap();
    assert!(db.edit(note, 1, edits).is_err());
    assert_eq!(db.document(note, 1).unwrap(), before);
    assert!(db.history(note).unwrap().is_empty());
}

#[test]
fn split_heading_preserves_paired_style_encoded_bytes_and_neighboring_special_leaves() {
    let mark = json!({"Type":"NodeTextMark","TextMarkType":"strong em",
        "TextMarkTextContent":"A&amp;&#x1F331;&#13;&#10;&#x4E2D;B","Properties":{"style":"color:red;"}});
    let ial = json!({"Type":"NodeKramdownSpanIAL","Data":"{: style=\"color:red;\"}","future":42});
    let math = json!({"Type":"NodeTextMark","TextMarkType":"inline-math","TextMarkInlineMathContent":"x^2"});
    let heading = json!({"Type":"NodeHeading","ID":LEFT,"HeadingLevel":3,
        "Properties":{"id":LEFT,"bookmark":"保留","custom-color":"blue"},
        "Children":[link(RIGHT),mark,ial,math]});
    let tail = para(RIGHT, json!([text("尾段")]));
    let (db, note) = setup(json!([heading, tail]));
    let before = db.document(note, 1).unwrap();
    // Displayed A&🌱 followed by one CRLF occupies five UTF-16 positions.
    expect_rollback(&db, note, vec![split(&[0, 1], 3)]);
    assert_eq!(db.edit(note, 1, vec![split(&[0, 1], 5)]).unwrap(), 2);
    let after = db.document(note, 2).unwrap();
    let blocks = &after["Children"];
    let (a, b) = (&blocks[0], &blocks[1]);
    assert_eq!(a["Type"], "NodeHeading");
    assert_eq!(a["HeadingLevel"], 3);
    assert_eq!(a["ID"], LEFT);
    assert_eq!(a["Properties"]["bookmark"], "保留");
    assert_eq!(a["Properties"]["custom-color"], "blue");
    assert_eq!(b["Type"], "NodeParagraph");
    assert!(b.get("HeadingLevel").is_none());
    assert!(b["Properties"].get("bookmark").is_none());
    assert!(b["Properties"].get("custom-color").is_none());
    let fresh = b["ID"].as_str().unwrap();
    assert_eq!(fresh.len(), 22);
    assert!(![LEFT, RIGHT, ROOT].contains(&fresh));
    assert_eq!(b["Properties"]["id"], fresh);
    assert_eq!(db.resolve_block(note, fresh).unwrap(), Some(note));
    let mut left = mark.clone();
    let mut right = mark;
    left["TextMarkTextContent"] = json!("A&amp;&#x1F331;&#13;&#10;");
    right["TextMarkTextContent"] = json!("&#x4E2D;B");
    assert_eq!(a["Children"], json!([link(RIGHT), left, ial]));
    assert_eq!(b["Children"], json!([right, ial, math]));
    assert_eq!(blocks[2], tail);
    assert!(matches!(
        db.edit(note, 1, vec![join(1)]),
        Err(Error::Conflict)
    ));
    db.restore(note, 2, 1).unwrap();
    assert_eq!(db.document(note, 3).unwrap(), before);
    assert_eq!(db.resolve_block(note, fresh).unwrap(), None);
    db.restore(note, 3, 2).unwrap();
    assert_eq!(db.document(note, 4).unwrap(), after);
}

#[test]
fn empty_and_boundary_splits_use_the_current_tree_with_one_revision_per_batch() {
    let (db, note) = setup(json!([
        para(LEFT, json!([])),
        para(RIGHT, json!([text("甲\r\n🌱乙")]))
    ]));
    let before = db.document(note, 1).unwrap();
    db.edit(
        note,
        1,
        vec![split(&[0], 0), split(&[2, 0], 2), split(&[3, 0], 2)],
    )
    .unwrap();
    let after = db.document(note, 2).unwrap();
    let blocks = after["Children"].as_array().unwrap();
    assert_eq!(blocks.len(), 5);
    assert_eq!(blocks[0]["ID"], LEFT);
    assert_eq!(blocks[2]["ID"], RIGHT);
    assert_eq!(blocks[2]["Children"], json!([text("甲\r\n")]));
    assert_eq!(blocks[3]["Children"], json!([text("🌱")]));
    assert_eq!(blocks[4]["Children"], json!([text("乙")]));
    let unique: std::collections::HashSet<_> =
        blocks.iter().map(|n| n["ID"].as_str().unwrap()).collect();
    assert_eq!(unique.len(), 5);
    assert_eq!(db.history(note).unwrap().len(), 1);
    db.restore(note, 2, 1).unwrap();
    assert_eq!(db.document(note, 3).unwrap(), before);
    for (rev, at) in [(3, 0), (4, 5)] {
        db.edit(note, rev, vec![split(&[1, 0], at), join(2)])
            .unwrap();
        assert_eq!(
            db.document(note, rev + 1).unwrap()["Children"][1]["Children"],
            json!([text("甲\r\n🌱乙")])
        );
    }
}

#[test]
fn join_moves_inline_content_without_losing_styles_and_restores_id_and_search_history() {
    let mut left = para(LEFT, json!([text("hello")]));
    left["Properties"]["name"] = json!("保留");
    let styled = json!({"Type":"NodeTextMark","TextMarkType":"strong","TextMarkTextContent":"world","Properties":{"style":"color:red;"}});
    let ial = json!({"Type":"NodeKramdownSpanIAL","Data":"{: style=\"color:red;\"}"});
    let right = para(RIGHT, json!([styled, ial, link(LEFT)]));
    let (db, note) = setup(json!([left, right]));
    let before = db.document(note, 1).unwrap();
    db.edit(note, 1, vec![join(1)]).unwrap();
    let after = db.document(note, 2).unwrap();
    let merged = &after["Children"][0];
    assert_eq!(after["Children"].as_array().unwrap().len(), 1);
    assert_eq!(merged["ID"], LEFT);
    assert_eq!(merged["Properties"]["name"], "保留");
    assert_eq!(
        merged["Children"],
        json!([text("hello"), styled, ial, link(LEFT)])
    );
    assert_eq!(db.resolve_block(note, RIGHT).unwrap(), None);
    assert_eq!(db.list(None, false, "helloworld", 0).unwrap()[0].id, note);
    db.restore(note, 2, 1).unwrap();
    assert_eq!(db.document(note, 3).unwrap(), before);
    assert_eq!(db.resolve_block(note, RIGHT).unwrap(), Some(note));
    assert!(db.list(None, false, "helloworld", 0).unwrap().is_empty());
}

#[test]
fn bad_paths_offsets_and_special_leaf_splits_do_not_commit_prior_operations() {
    let leaves = json!([
        text("甲🌱乙"),link(ROOT),
        {"Type":"NodeTextMark","TextMarkType":"inline-math","TextMarkInlineMathContent":"x+y"},
        {"Type":"NodeTextMark","TextMarkType":"tag","TextMarkTextContent":"重要"},
        {"Type":"NodeImage","Children":[{"Type":"NodeLinkDest","Data":"assets/p.png"}]},
        {"Type":"NodeText","Data":"abc"},{"Type":"NodeKramdownSpanIAL","Data":"{: orphan}"}
    ]);
    let quote = json!({"Type":"NodeBlockquote","ID":"quote","Children":[para(RIGHT,json!([text("句子")]))]});
    let (db, note) = setup(json!([para(LEFT, leaves), quote]));
    for edit in [
        split(&[], 0),
        split(&[0], 0),
        split(&[1, 0], 1),
        split(&[1, 0, 0], 1),
        split(&[usize::MAX, 0], 0),
        split(&[0, usize::MAX], 0),
        split(&[0, 0], 2),
        split(&[0, 0], usize::MAX),
        split(&[0, 1], 1),
        split(&[0, 2], 1),
        split(&[0, 3], 1),
        split(&[0, 4], 1),
        split(&[0, 5], 1),
        split(&[0, 6], 1),
        join(0),
        join(usize::MAX),
        join(1),
    ] {
        expect_rollback(
            &db,
            note,
            vec![
                Edit::Bookmark {
                    index: Some(0),
                    label: "回滚".into(),
                },
                edit,
            ],
        );
    }
    // A failed first edit must not initialize a previously unstructured note.
    let local = db
        .create(
            1,
            Draft {
                title: "plain".into(),
                body: "raw".into(),
            },
        )
        .unwrap();
    assert!(!db.get(local).unwrap().structured);
    assert!(db.edit(local, 1, vec![split(&[0, 0], 1), join(0)]).is_err());
    assert!(!db.get(local).unwrap().structured);
    assert!(db.history(local).unwrap().is_empty());
}

#[test]
fn join_refuses_nonparagraphs_and_any_right_block_metadata_that_would_be_lost() {
    let ordinary = para(LEFT, json!([text("a")]));
    let mut heading = para(RIGHT, json!([text("b")]));
    heading["Type"] = json!("NodeHeading");
    heading["HeadingLevel"] = json!(1);
    let (db, note) = setup(json!([heading, ordinary]));
    expect_rollback(&db, note, vec![join(1)]);
    let mut protected = vec![heading];
    for key in ["bookmark", "name", "custom-note", "style", "fold"] {
        let mut node = para(RIGHT, json!([text("b")]));
        node["Properties"][key] = json!("keep");
        protected.push(node);
    }
    let mut future = para(RIGHT, json!([text("b")]));
    future["future"] = json!({"version":8});
    protected.push(future);
    protected.push(para(
        RIGHT,
        json!([{"Type":"NodeText","Data":"child","ID":"nested"}]),
    ));
    for second in protected {
        let (db, note) = setup(json!([ordinary, second]));
        expect_rollback(&db, note, vec![join(1)]);
        assert_eq!(db.resolve_block(note, RIGHT).unwrap(), Some(note));
    }
}

#[test]
fn current_document_title_inline_and_newly_added_backlinks_prevent_removing_an_id() {
    let left = para(LEFT, json!([text("左侧")]));
    let right = para(RIGHT, json!([text("右侧")]));
    let (db, note) = setup(json!([left, right]));
    // The final tree must also be checked for references created within the
    // same batch, even when no reference was indexed before the join.
    expect_rollback(
        &db,
        note,
        vec![
            join(1),
            Edit::Reference {
                index: 0,
                target: RIGHT.into(),
                label: "新增引用".into(),
            },
        ],
    );
    let (db, note) = setup(json!([
        left,
        para(RIGHT, json!([text("右侧"), link(RIGHT)]))
    ]));
    expect_rollback(&db, note, vec![join(1)]);
    let mut rich = doc(ROOT, json!([left, right]));
    rich["Spec"] = json!("7");
    rich["DocumentTitle"] = json!({"spec":1,"format":"inline-ast","content":json!([text("标题"),link(RIGHT)]).to_string()});
    let mut db = Store::open(":memory:").unwrap();
    let note = db.import(1, vec![rich.to_string()]).unwrap()[0];
    expect_rollback(&db, note, vec![join(1)]);
}

#[test]
fn other_notebook_backlink_rejects_whole_batch_but_trash_and_unrelated_workspaces_do_not() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = Store::open(":memory:").unwrap();
    let target = doc(
        ROOT,
        json!([
            para(LEFT, json!([text("alpha")])),
            para(RIGHT, json!([text("beta")]))
        ]),
    );
    let refs = json!([para("ref", json!([link(RIGHT)]))]);
    for (book, key, data) in [
        ("a", ROOT, target.clone()),
        ("b", FROM, doc(FROM, refs.clone())),
    ] {
        let folder = dir.path().join(book);
        fs::create_dir_all(folder.join(".siyuan")).unwrap();
        fs::write(
            folder.join(".siyuan/conf.json"),
            json!({"name":book}).to_string(),
        )
        .unwrap();
        fs::write(folder.join(format!("{key}.sy")), data.to_string()).unwrap();
    }
    let books = db.import_workspace(dir.path()).unwrap().books;
    let note = db.tree(books[0]).unwrap()[0].id;
    let referring = db.tree(books[1]).unwrap()[0].id;
    assert_eq!(db.resolve_block(referring, RIGHT).unwrap(), Some(note));
    let before = db.document(note, 1).unwrap();
    let batch = || {
        vec![
            Edit::Text {
                path: vec![0, 0],
                text: "changed".into(),
            },
            join(1),
        ]
    };
    expect_rollback(&db, note, batch());
    assert!(
        db.list(Some(books[0]), false, "changed", 0)
            .unwrap()
            .is_empty()
    );
    assert_eq!(db.links(note).unwrap()[0].id, referring);
    db.trash(referring, 1, true).unwrap();
    // A local note outside this imported workspace cannot resolve RIGHT.
    let foreign = db
        .import(1, vec![doc("foreign", refs).to_string()])
        .unwrap()[0];
    assert_eq!(db.resolve_block(foreign, RIGHT).unwrap(), None);
    db.edit(note, 1, batch()).unwrap();
    assert_eq!(db.get(note).unwrap().body, "changedbeta");
    assert_eq!(db.original(note).unwrap(), target.to_string());
    db.restore(note, 2, 1).unwrap();
    db.trash(referring, 2, false).unwrap();
    assert_eq!(db.document(note, 3).unwrap(), before);
    assert_eq!(db.resolve_block(referring, RIGHT).unwrap(), Some(note));
    assert_eq!(db.links(note).unwrap()[0].id, referring);
}

#[test]
fn wire_edits_round_trip_empty_native_paragraphs_without_a_text_leaf() {
    for empty in [
        json!({"Type":"NodeParagraph","ID":LEFT}),
        json!({"Type":"NodeParagraph","ID":LEFT,"Children":null}),
        para(LEFT, json!([])),
    ] {
        let (db, note) = setup(json!([empty, para(RIGHT, json!([text("后续")]))]));
        expect_rollback(&db, note, vec![split(&[0], 1)]);
        let edits: Vec<Edit> = serde_json::from_value(json!([
            {"kind":"split_block","path":[0],"offset":0},
            {"kind":"join_previous","index":1},
            {"kind":"join_previous","index":1}
        ]))
        .unwrap();
        db.edit(note, 1, edits).unwrap();
        let root = db.document(note, 2).unwrap();
        assert_eq!(root["Children"].as_array().unwrap().len(), 1);
        assert_eq!(root["Children"][0]["ID"], LEFT);
        assert_eq!(db.get(note).unwrap().body, "后续");
    }
}

#[test]
fn ambiguous_ids_standalone_attributes_and_nested_blocks_are_never_reassigned() {
    let left = para(LEFT, json!([text("left")]));
    let right = para(RIGHT, json!([text("right")]));
    let mut mismatched = right.clone();
    mismatched["Properties"]["id"] = json!(ROOT);
    for children in [
        json!([left, left]),
        json!([left, mismatched]),
        json!([left,right,{"Type":"NodeKramdownBlockIAL","Data":"{: bookmark=\"keep\"}"}]),
        json!([
            left,
            para(
                RIGHT,
                json!([text("right"),{"Type":"NodeList","Children":[]}])
            )
        ]),
    ] {
        let (db, note) = setup(children);
        expect_rollback(&db, note, vec![split(&[1, 0], 1)]);
        expect_rollback(&db, note, vec![join(1)]);
    }
}
