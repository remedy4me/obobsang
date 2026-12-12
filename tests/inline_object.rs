use obobsang::{Error, Store, blocks::Edit, live::Line};
use serde_json::{Value, json};
use std::fs;

const SRC: &str = "20261226000000-obj0000";
const LINE: &str = "20261226000001-obj0001";
const DOC: &str = "20261226000002-obj0002";
const HEAD: &str = "20261226000003-obj0003";
const KEY: &str = "custom-sy-tag-created";

fn source(parts: Value) -> String {
    json!({"Type":"NodeDocument","Spec":"2","ID":SRC,"Properties":{"title":"编辑"},"Children":[{"Type":"NodeParagraph","ID":LINE,"Properties":{"id":LINE,"custom-safe":"keep"},"Children":parts}]}).to_string()
}
fn target() -> String {
    json!({"Type":"NodeDocument","Spec":"2","ID":DOC,"Properties":{"title":"引用目标"},"Children":[{"Type":"NodeHeading","HeadingLevel":2,"ID":HEAD,"Properties":{"alias":"会议","memo":"不要泄露"},"Children":[{"Type":"NodeText","Data":"标题 & 计划"}]}]}).to_string()
}
fn open(parts: Value) -> (Store, i64, i64) {
    let mut db = Store::open(":memory:").unwrap();
    let ids = db.import(1, vec![source(parts), target()]).unwrap();
    (db, ids[0], ids[1])
}
fn edit(index: usize, offset: Option<usize>, old: Option<&str>, value: Value) -> Edit {
    serde_json::from_value(json!({"kind":"inline_object","patch":{"parent":[0],"index":index,"offset":offset,"old":old,"value":value}})).unwrap()
}
fn line(parts: Value) -> Line {
    serde_json::from_value(json!({"path":[0],"id":LINE,"parts":parts})).unwrap()
}
fn one(style: &str) -> Line {
    line(json!([["NodeTextMark", style, null]]))
}
fn link(target: &str, subtype: &str) -> Value {
    json!({"kind":"reference","text":"标题 & 计划","subtype":subtype,"target":target})
}
fn suggest(db: &Store, id: i64, kind: &str, query: &str) -> Value {
    db.full_search(&json!({"inline":kind,"note":id,"source":LINE,"query":query}))
        .unwrap()["items"]
        .take()
}
#[test]
fn suggestions_find_titles_aliases_text_and_uris_without_exposing_markup() {
    let (db, id, other) = open(json!([]));
    for (query, wanted) in [
        ("", DOC),
        ("引用目标", DOC),
        ("计划", HEAD),
        ("会议", HEAD),
        ("siyuan://blocks/20261226000003-obj0003", HEAD),
        ("((20261226000003-obj0003))", HEAD),
    ] {
        let result = suggest(&db, id, "reference", query);
        assert_eq!(result[0]["id"], wanted, "{query}: {result}");
        assert!(!result.to_string().contains("不要泄露"));
    }
    for q in [LINE, SRC] {
        assert_eq!(suggest(&db, id, "reference", q), json!([]))
    }
    db.trash(other, 1, true).unwrap();
    assert_eq!(suggest(&db, id, "reference", HEAD), json!([]));
}
#[test]
fn workspace_and_collision_guards_apply_to_search_and_save() {
    let dir = tempfile::tempdir().unwrap();
    let book = dir.path().join("20261226000000-box0001");
    fs::create_dir_all(book.join(".siyuan")).unwrap();
    fs::write(
        book.join(".siyuan/conf.json"),
        r#"{"name":"导入副本","closed":false}"#,
    )
    .unwrap();
    fs::write(book.join(format!("{DOC}.sy")), target()).unwrap();
    let mut db = Store::open(":memory:").unwrap();
    let id = db.import(1, vec![source(json!([]))]).unwrap()[0];
    db.import_workspace(dir.path()).unwrap();
    assert_eq!(suggest(&db, id, "reference", HEAD), json!([]));
    assert_eq!(suggest(&db, id, "reference", "计划"), json!([]));
    let add = |db: &Store| {
        db.edit_live(
            id,
            1,
            vec![edit(0, None, None, link(HEAD, "d"))],
            vec![one("block-ref")],
        )
    };
    assert!(add(&db).is_err());
    db.import(
        1,
        vec![
            target().replace(DOC, "20261226000005-obj0005"),
            target().replace(DOC, "20261226000004-obj0004"),
        ],
    )
    .unwrap();
    assert_eq!(suggest(&db, id, "reference", HEAD), json!([]));
    assert!(add(&db).is_err());
    assert!(db.history(id).unwrap().is_empty());
}
#[test]
fn reference_edits_track_dynamic_labels_and_static_text_independently() {
    let (db, id, other) = open(json!([]));
    let before = db.original(id).unwrap();
    let add = || {
        db.edit_live(
            id,
            1,
            vec![edit(0, None, None, link(HEAD, "d"))],
            vec![one("block-ref")],
        )
    };
    let rev = add().unwrap().revision;
    assert!(matches!(add(), Err(Error::Conflict)));
    assert_eq!(
        db.document(id, rev).unwrap()["Children"][0]["Children"][0]["TextMarkTextContent"],
        "标题 &amp; 计划"
    );
    assert_eq!(db.resolve_block(id, HEAD).unwrap(), Some(other));
    assert!(
        db.references(other, 1)
            .unwrap()
            .items
            .iter()
            .any(|v| v.source_block == LINE && v.incoming)
    );
    db.edit(
        other,
        1,
        vec![Edit::Text {
            path: vec![0, 0],
            text: "后来标题".into(),
        }],
    )
    .unwrap();
    assert_eq!(
        db.dynamic_anchors(id, rev).unwrap().items[0].text,
        "后来标题"
    );
    let rev = db
        .edit_live(
            id,
            rev,
            vec![edit(0, None, Some("block-ref"), link(DOC, "s"))],
            vec![one("block-ref")],
        )
        .unwrap()
        .revision;
    assert!(db.dynamic_anchors(id, rev).unwrap().items.is_empty());
    assert_eq!(db.references(id, rev).unwrap().items[0].target_block, DOC);
    let rev = db
        .edit_live(
            id,
            rev,
            vec![edit(
                0,
                None,
                Some("block-ref"),
                json!({"kind":"text","text":"保留文字"}),
            )],
            vec![line(json!([["NodeText", null, "保留文字"]]))],
        )
        .unwrap()
        .revision;
    assert!(db.references(id, rev).unwrap().items.is_empty());
    assert_eq!(db.original(id).unwrap(), before);
    let back = db.restore(id, rev, 1).unwrap();
    assert_eq!(
        db.document(id, back).unwrap(),
        serde_json::from_str::<Value>(&before).unwrap()
    );
}
#[test]
fn tags_update_dates_and_move_across_split_without_losing_foreign_properties() {
    let (db, id, _) = open(json!([{"Type":"NodeText","Data":"前🌱后"}]));
    let patch = |text: &str| json!({"kind":"tag","text":text});
    let expected = || {
        line(json!([
            ["NodeText", null, "前🌱"],
            ["NodeTextMark", "tag", null],
            ["NodeText", null, "后"]
        ]))
    };
    let rev = db
        .edit_live(
            id,
            1,
            vec![edit(0, Some(3), None, patch("分类/甲"))],
            vec![expected()],
        )
        .unwrap()
        .revision;
    assert_eq!(suggest(&db, id, "tag", "分类")[0]["text"], "分类/甲");
    let rev = db
        .edit_live(
            id,
            rev,
            vec![edit(1, None, Some("tag"), patch("分类/乙"))],
            vec![expected()],
        )
        .unwrap()
        .revision;
    let before = db.document(id, rev).unwrap();
    let date = &before["Children"][0]["Properties"][KEY];
    assert!(date.as_str().unwrap().contains("分类/乙"));
    assert!(!date.as_str().unwrap().contains("分类/甲"));
    let rev = db
        .edit_live(
            id,
            rev,
            vec![Edit::SplitBlock {
                path: vec![0, 0],
                offset: 3,
            }],
            vec![line(json!([["NodeText", null, "前🌱"]]))],
        )
        .unwrap()
        .revision;
    let after = db.document(id, rev).unwrap();
    assert_eq!(after["Children"][0]["Properties"]["custom-safe"], "keep");
    assert!(after["Children"][0]["Properties"][KEY].is_null());
    assert_eq!(after["Children"][1]["Properties"][KEY], *date);
    assert_eq!(db.markers(None, true).unwrap()[0].label, "分类/乙");
}
#[test]
fn safe_links_and_removal_preserve_escape_roundtrip() {
    let (db, id, _) = open(json!([]));
    let link = json!({"kind":"link","href":"https://example.org/?x=1&b=2","title":"A & B","text":"<网站>"});
    db.edit_live(
        id,
        1,
        vec![edit(0, None, None, link.clone())],
        vec![one("a")],
    )
    .unwrap();
    let visible = db.display_document(id, 2).unwrap();
    let mark = &visible["Children"][0]["Children"][0];
    assert_eq!(mark["TextMarkAHref"], link["href"]);
    assert_eq!(mark["TextMarkATitle"], link["title"]);
    assert_eq!(mark["TextMarkTextContent"], link["text"]);
    db.edit_live(
        id,
        2,
        vec![edit(0, None, Some("a"), json!({"kind":"remove"}))],
        vec![line(json!([]))],
    )
    .unwrap();
    assert_eq!(
        db.document(id, 3).unwrap()["Children"][0]["Children"],
        json!([])
    );
}
#[test]
fn rejected_targets_unsafe_links_and_protected_marks_do_not_partially_save() {
    let (db, id, target) = open(json!([]));
    db.trash(target, 1, true).unwrap();
    for value in [
        link(HEAD, "d"),
        link(SRC, "s"),
        link(LINE, "s"),
        link(DOC, "x"),
        link("bad", "d"),
        json!({"kind":"tag","text":"一级//二级"}),
        json!({"kind":"tag","text":"#覆盖#"}),
        json!({"kind":"link","text":"坏","title":"","href":"javascript:alert(1)"}),
        json!({"kind":"link","text":"资源","title":"","href":"file:///etc/passwd"}),
    ] {
        let style = match value["kind"].as_str().unwrap() {
            "tag" => "tag",
            "link" => "a",
            _ => "block-ref",
        };
        assert!(
            db.edit_live(
                id,
                1,
                vec![edit(0, None, None, value.clone())],
                vec![one(style)]
            )
            .is_err(),
            "{value}"
        );
    }
    assert!(db.history(id).unwrap().is_empty());
    let mark = json!({"Type":"NodeTextMark","TextMarkType":"tag","TextMarkTextContent":"原标签"});
    for parts in [
        json!([{"Type":"NodeTextMark","TextMarkType":"tag","TextMarkTextContent":"原标签","Properties":{"style":"keep"}}]),
        json!([mark,{"Type":"NodeKramdownSpanIAL","Data":"{: custom-a=\"x\"}"}]),
    ] {
        let (db, id, _) = open(parts.clone());
        let line = line(json!([["NodeTextMark", "tag", null]]));
        assert!(
            db.edit_live(
                id,
                1,
                vec![edit(
                    0,
                    None,
                    Some("tag"),
                    json!({"kind":"tag","text":"新标签"})
                )],
                vec![line]
            )
            .is_err()
        );
        assert_eq!(
            db.document(id, 1).unwrap()["Children"][0]["Children"],
            parts
        );
    }
}

#[test]
fn adjacent_same_target_references_keep_a_native_separator() {
    let (db, id, _) = open(json!([]));
    db.edit_live(
        id,
        1,
        vec![
            edit(0, None, None, link(HEAD, "d")),
            edit(1, None, None, link(HEAD, "s")),
        ],
        vec![line(json!([
            ["NodeTextMark", "block-ref", null],
            ["NodeText", null, " "],
            ["NodeTextMark", "block-ref", null]
        ]))],
    )
    .unwrap();
    let doc = db.document(id, 2).unwrap();
    let marks = &doc["Children"][0]["Children"];
    assert_eq!(marks[0]["TextMarkBlockRefSubtype"], "d");
    assert_eq!(marks[1]["Data"], " ");
    assert_eq!(marks[2]["TextMarkBlockRefSubtype"], "s");
}

#[test]
fn desktop_session_finds_sibling_by_alias_and_id_and_reopens_after_cancel() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("notes.sqlite");
    let mut db = Store::open(&path).unwrap();
    let id = db
        .import(1, vec![include_str!("fixtures/objects.sy").to_owned()])
        .unwrap()[0];
    let sessions = obobsang::search::Sessions::default();
    let session = sessions.open("main").unwrap();
    let request = |query: &str| json!({"inline":"reference","note":id,"source":LINE,"query":query});
    let r = session.query(&path, &request("会议")).unwrap();
    assert_eq!(r["items"][0]["id"], HEAD);
    assert_eq!(r["items"][0]["text"], "标题计划");
    sessions.close("main");
    assert!(session.query(&path, &request(HEAD)).is_err());
    assert_eq!(
        sessions
            .open("main")
            .unwrap()
            .query(&path, &request(HEAD))
            .unwrap(),
        r
    );
}
