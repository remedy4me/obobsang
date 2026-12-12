use obobsang::{Store, blocks::Edit};
use rusqlite::{Connection, params};
use serde_json::json;

const EDITOR: &str = include_str!("fixtures/math-editor.sy");
const IMPORT: &str = include_str!("fixtures/math-import.sy");
#[test]
fn original_and_editor_math_share_visible_text_and_keep_exact_sources() {
    let mut store = Store::open(":memory:").unwrap();
    let ids = store.import(1, vec![EDITOR.into(), IMPORT.into()]).unwrap();
    let mut bodies = Vec::new();
    for (&id, raw) in ids.iter().zip([EDITOR, IMPORT]) {
        let visible = store.display_document(id, 1).unwrap();
        let text = &visible["Children"][0]["Children"];
        assert_eq!(
            text[1]["TextMarkTextContent"],
            "粗斜体 A < B & C > D \"原文\""
        );
        assert_eq!(
            text[3]["TextMarkInlineMathContent"],
            r"0 < x < 1 \quad y > 0 \quad \text{A \& B}"
        );
        let body = store.get(id).unwrap().body;
        assert!(body.contains("0 < x < 1") && body.contains(r"a & \frac"));
        bodies.push(body);
        assert_eq!(store.original(id).unwrap(), raw);
        assert!(store.history(id).unwrap().is_empty());
    }
    assert_eq!(bodies[0], bodies[1]);
    assert_eq!(
        store
            .search(None, "0 < x < 1", "", "", None)
            .unwrap()
            .hits
            .len(),
        2
    );
    assert_eq!(store.list(None, false, "B & C > D", 0).unwrap().len(), 2);
    assert!(store.list(None, false, "&lt;", 0).unwrap().is_empty());
}

fn sample(id: &str) -> String {
    json!({"Type":"NodeDocument","ID":id,"Spec":"2","Properties":{"title":"样例"},"Children":[
        {"Type":"NodeParagraph","ID":format!("{id}-p"),"Children":[
            {"Type":"NodeTextMark","TextMarkType":"strong","TextMarkTextContent":"A &lt; B"},
            {"Type":"NodeKramdownSpanIAL","Data":"{: memo=\"hidden\"}"},
            {"Type":"NodeText","Data":" &amp;"}]}]})
    .to_string()
}

#[test]
fn marks_are_encoded_once_and_ial_does_not_leak_into_fts() {
    let mut store = Store::open(":memory:").unwrap();
    let raw = sample("source");
    let id = store.import(1, vec![raw.clone()]).unwrap()[0];
    assert_eq!(store.get(id).unwrap().body, "A < B &amp;");
    assert_eq!(store.attributes(id, 1).unwrap()[1].preview, "A < B");
    let text = "&amp; <a> \"字\"";
    store
        .edit(
            id,
            1,
            vec![
                Edit::Text {
                    path: vec![0, 0],
                    text: text.into(),
                },
                Edit::Tag {
                    index: 0,
                    label: "R&D/甲".into(),
                },
                Edit::Bookmark {
                    index: Some(0),
                    label: "A &lt; B".into(),
                },
            ],
        )
        .unwrap();
    let doc = store.document(id, 2).unwrap();
    let parts = &doc["Children"][0]["Children"];
    assert_eq!(
        parts[0]["TextMarkTextContent"],
        "&amp;amp; &lt;a&gt; &quot;字&quot;"
    );
    assert_eq!(parts[1]["Data"], "{: memo=\"hidden\"}");
    assert_eq!(parts[3]["TextMarkTextContent"], "R&amp;D/甲");
    let view = store.display_document(id, 2).unwrap();
    assert_eq!(
        view["Children"][0]["Children"][0]["TextMarkTextContent"],
        text
    );
    assert_eq!(view["Children"][0]["Properties"]["bookmark"], "A &lt; B");
    assert_eq!(store.markers(None, true).unwrap()[0].label, "R&D/甲");
    assert_eq!(store.markers(None, false).unwrap()[0].label, "A &lt; B");
    assert_eq!(
        store
            .search(None, text, "", "R&D", None)
            .unwrap()
            .hits
            .len(),
        1
    );
    assert!(store.list(None, false, "hidden", 0).unwrap().is_empty());
    store.restore(id, 2, 1).unwrap();
    assert_eq!(store.original(id).unwrap(), raw);
    assert_eq!(store.get(id).unwrap().body, "A < B &amp;");
}

#[test]
fn pre_upgrade_projection_refreshes_only_matching_rows_without_an_edit() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("old.db");
    drop(Store::open(&path).unwrap());
    let raw = sample("old");
    let old = "A &lt; B{: memo=\"hidden\"} &amp;";
    let edited = "A &lt; B (手工修改)";
    {
        let db = Connection::open(&path).unwrap();
        db.execute(
            "DELETE FROM migrations WHERE name='body-mark-entities-v1'",
            [],
        )
        .unwrap();
        for (key, body) in [("old", old), ("edited", edited)] {
            db.execute("INSERT INTO notes(book,title,body,revision,updated,source_id,source) VALUES(1,'样例',?,2,1234,?,?)",
                params![body,key,sample(key)]).unwrap();
        }
        db.execute("INSERT INTO history(note,revision,title,body,updated,structure) VALUES(1,1,'原题',?,1000,?)",
              params![old,raw]).unwrap();
    }
    for _ in 0..2 {
        let store = Store::open(&path).unwrap();
        assert_eq!(store.original(1).unwrap(), raw);
        assert_eq!(store.get(1).unwrap().body, "A < B &amp;");
        assert_eq!(store.get(2).unwrap().body, edited);
        assert_eq!(store.list(None, false, "A < B", 0).unwrap().len(), 1);
        assert!(store.list(None, false, "hidden", 0).unwrap().is_empty());
        assert_eq!(store.history(1).unwrap().len(), 1);
        assert!(store.history(2).unwrap().is_empty());
        let db = Connection::open(&path).unwrap();
        let state:(i64,i64,String,String)=db.query_row("SELECT n.revision,n.updated,n.structure,h.body FROM notes n JOIN history h ON n.id=h.note WHERE n.id=1",[],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))).unwrap();
        assert_eq!(state, (2, 1234, raw.clone(), old.into()));
    }
    let store = Store::open(&path).unwrap();
    store.restore(1, 2, 1).unwrap();
    assert_eq!(store.get(1).unwrap().body, "A < B &amp;");
    assert_eq!(store.get(1).unwrap().title, "原题");
    assert_eq!(store.history(1).unwrap().len(), 2);
}
