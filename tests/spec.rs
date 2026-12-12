use obobsang::{Draft, Store, blocks::Edit, md_import::TextFile};
use rusqlite::Connection;
use serde_json::{Value, json};

fn doc(id: &str, spec: &str, title: &str) -> Value {
    json!({"ID":id,"Spec":spec,"Type":"NodeDocument","Properties":{"title":title,"other":"keep"},
        "Children":[{"ID":format!("{id}-p"),"Type":"NodeParagraph","Children":[{"Type":"NodeText","Data":"body"}]}]})
}
fn draft(title: &str) -> Draft {
    Draft {
        title: title.into(),
        body: "body".into(),
    }
}

#[test]
fn plain_titles_decode_once_and_only_upgrade_on_slash() {
    for (spec, raw_title, text, version) in [
        ("4", "A／B%2F&amp;#47;", "A／B%2F&#47;", "4"),
        ("6", "Legacy/A **literal**", "Legacy/A **literal**", "6"),
        ("7", "A&#47;B", "A/B", "7"),
        ("2", "A&sol;B", "A/B", "6"),
        ("3", "A&#x2f;B", "A/B", "6"),
        (
            "5",
            "A_esc_newline_&lt;B&gt;&unknown;",
            "A\n<B>&unknown;",
            "5",
        ),
    ] {
        let mut db = Store::open(":memory:").unwrap();
        let raw = format!("\u{feff}{}", doc("a", spec, raw_title));
        let id = db.import(1, vec![raw.clone()]).unwrap()[0];
        assert_eq!(db.get(id).unwrap().title, text);
        db.edit(
            id,
            1,
            vec![Edit::Text {
                path: vec![0, 0],
                text: "changed".into(),
            }],
        )
        .unwrap();
        let root = db.document(id, 2).unwrap();
        assert_eq!(root["Spec"], version);
        assert_eq!(root["Properties"]["title"], raw_title);
        assert_eq!(db.get(id).unwrap().title, text);
        db.save(id, 2, draft("计划 / A & B <测试>")).unwrap();
        let expected = if spec == "7" { "7" } else { "6" };
        let root = db.document(id, 3).unwrap();
        assert_eq!(root["Spec"], expected);
        assert_eq!(root["Properties"]["title"], "计划 / A &amp; B &lt;测试&gt;");
        assert_eq!(root["Properties"]["other"], "keep");
        db.save(id, 3, draft("simple")).unwrap();
        assert_eq!(db.document(id, 4).unwrap()["Spec"], expected);
        assert_eq!(db.original(id).unwrap(), raw);
        db.restore(id, 4, 1).unwrap();
        assert_eq!(db.get(id).unwrap().title, text);
    }
}

#[test]
fn native_move_and_markdown_titles_round_trip_literally() {
    let mut db = Store::open(":memory:").unwrap();
    let title = "A / &amp; {B} \"C\" _esc_newline_esc_newline\nD";
    let id = db.create(1, draft(title)).unwrap();
    let book = db.add_book("dest").unwrap();
    db.move_note(id, 1, None, book).unwrap();
    let md = db
        .import_text(
            book,
            vec![TextFile {
                name: "A &amp; B.md".into(),
                content: "body".into(),
            }],
        )
        .unwrap()[0];
    for (note, text, spec) in [(id, title, "6"), (md, "A &amp; B", "2")] {
        let stored = db.get(note).unwrap();
        assert_eq!(stored.title, text);
        let root = db.document(note, stored.revision).unwrap();
        assert_eq!(root["Spec"], spec);
        assert!(
            root["Properties"]["title"]
                .as_str()
                .unwrap()
                .contains("&amp;amp;")
        );
        let mut copy = Store::open(":memory:").unwrap();
        let other = copy.import(1, vec![root.to_string()]).unwrap()[0];
        assert_eq!(copy.get(other).unwrap().title, text);
    }
}

#[test]
fn reject_rich_or_ambiguous_sources_atomically() {
    let mut db = Store::open(":memory:").unwrap();
    let mut title = doc("b", "7", "test");
    title["DocumentTitle"] = json!({"Children":[]});
    let mut cell = doc("b", "4", "test");
    cell["Children"][0]["Children"][0]["TableCellRich"] = Value::Null;
    let mut marker = doc("b", "5", "test");
    marker["Children"][0]["Properties"]["custom-sy-table-rich"] = json!("1");
    let raw = doc("b", "6", "test").to_string();
    for invalid in [
        title.to_string(),
        title.to_string().replace("DocumentTitle", "documentTitle"),
        cell.to_string(),
        marker.to_string(),
        doc("b", "8", "test").to_string(),
        raw.replacen('{', r#"{"Spec":"8","#, 1),
        raw.replace(r#""title":"test""#, r#""title":"x","title":"test""#),
    ] {
        assert!(
            db.import(1, vec![doc("a", "6", "ok").to_string(), invalid])
                .is_err()
        );
        assert!(db.list(None, false, "", 0).unwrap().is_empty());
    }
}

#[test]
fn migration_only_updates_pristine_imports_once_and_keeps_fts_and_history() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("old.db");
    let db = Connection::open(&path).unwrap();
    db.execute_batch(include_str!("../src/schema.sql")).unwrap();
    let title = "legacy&amp;#47;B";
    let raw = format!("\u{feff}{}", doc("a", "2", title));
    db.execute(
        "INSERT INTO notes(book,title,body,source_id,source,updated) VALUES(1,?1,'body','a',?2,42)",
        [title, &raw],
    )
    .unwrap();
    db.execute(
        "INSERT INTO notes(book,title,body) VALUES(1,?1,'native')",
        [title],
    )
    .unwrap();
    db.execute(
        "INSERT INTO notes(book,title,body,source_id,source) VALUES(1,?1,'body','b',?2)",
        [title, &doc("b", "2", title).to_string()],
    )
    .unwrap();
    db.execute("UPDATE notes SET body='edited', revision=2 WHERE id=3", [])
        .unwrap();
    drop(db);
    for _ in 0..2 {
        let store = Store::open(&path).unwrap();
        let first = store.get(1).unwrap();
        assert_eq!(first.title, "legacy&#47;B");
        assert_eq!(first.revision, 1);
        assert_eq!(store.original(1).unwrap(), raw);
        assert!(store.history(1).unwrap().is_empty());
        assert_eq!(store.get(2).unwrap().title, title);
        assert_eq!(store.get(3).unwrap().title, title);
        assert_eq!(store.history(3).unwrap()[0].title, title);
        let rows = store.list(None, false, "y&#47", 0).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].updated, 42);
        assert_eq!(store.list(None, false, "amp", 0).unwrap().len(), 2);
        let db = Connection::open(&path).unwrap();
        assert_eq!(
            db.query_row("SELECT structure FROM notes WHERE id=1", [], |r| r
                .get::<_, String>(0))
                .unwrap(),
            raw
        );
    }
    let store = Store::open(&path).unwrap();
    store.save(1, 1, draft("changed")).unwrap();
    assert_eq!(store.history(1).unwrap()[0].title, "legacy&#47;B");
    assert!(store.list(None, false, "y&#47", 0).unwrap().is_empty());
}

#[test]
#[ignore = "requires the original SiYuan checkout"]
fn kernel_legacy_title_fixture() {
    let raw =
        std::fs::read_to_string("../siyuanVIP/kernel/treenode/testdata/document-title-legacy.sy")
            .unwrap();
    let mut db = Store::open(":memory:").unwrap();
    let id = db.import(1, vec![raw.clone()]).unwrap()[0];
    assert_eq!(db.get(id).unwrap().title, "Legacy/A **literal**");
    assert_eq!(
        db.document(id, 1).unwrap(),
        serde_json::from_str::<Value>(&raw).unwrap()
    );
}
