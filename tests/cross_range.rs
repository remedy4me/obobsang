use obobsang::{Error, Store, blocks::Edit, live::Line};
use serde_json::{Value, json};

const FIXTURE: &str = include_str!("fixtures/nested.sy");
fn open() -> (Store, i64) {
    let mut db = Store::open(":memory:").unwrap();
    let id = db.import(1, vec![FIXTURE.into()]).unwrap()[0];
    (db, id)
}
fn edits() -> Vec<Edit> {
    vec![
        Edit::Text {
            path: vec![0, 0, 3, 0, 0, 0],
            text: "新值".into(),
        },
        Edit::Text {
            path: vec![0, 1, 1, 0],
            text: String::new(),
        },
        Edit::FormatRange {
            parent: vec![1, 1],
            first: 0,
            start: 0,
            last: 0,
            end: 1,
            style: "strong".into(),
        },
    ]
}
fn prediction() -> Value {
    json!([
        {"path":[0,0,3,0,0],"id":"20261203120014-nest014","parts":[["NodeText",null,"新值"]],
            "scope":[["NodeList","20261203120001-nest001",3],["NodeListItem","20261203120002-nest002",3],
                ["NodeList","20261203120012-nest012",1],["NodeListItem","20261203120013-nest013",1]]},
        {"path":[0,1,1],"id":"20261203120007-nest007","parts":[["NodeText",null,""]],
            "scope":[["NodeList","20261203120001-nest001",3],["NodeListItem","20261203120006-nest006",3]]},
        {"path":[1,1],"id":"20261203120009-nest009",
            "parts":[["NodeTextMark","strong","前"],["NodeText",null,"段"]],
            "scope":[["NodeBlockquote","20261203120008-nest008",null]]}
    ])
}
fn lines(value: Value) -> Vec<Line> {
    serde_json::from_value(value).unwrap()
}
#[test]
fn cross_container_commit_updates_ancestors_preserves_markers_and_is_one_history_step() {
    let (db, id) = open();
    let old = db.document(id, 1).unwrap();
    let saved = db.edit_live(id, 1, edits(), lines(prediction())).unwrap();
    assert_eq!(saved.revision, 2);
    let new = db.document(id, 2).unwrap();
    for path in [
        "/Children/0",
        "/Children/0/Children/0",
        "/Children/0/Children/0/Children/3",
        "/Children/1",
    ] {
        let a = old.pointer(path).unwrap();
        let b = new.pointer(path).unwrap();
        assert_eq!(a["ID"], b["ID"]);
        assert_ne!(a["Properties"]["updated"], b["Properties"]["updated"]);
    }
    for path in [
        "/Children/0/Children/0/Children/0",
        "/Children/0/Children/1/Children/0",
        "/Children/1/Children/0",
        "/Children/2",
        "/Children/3",
    ] {
        assert_eq!(old.pointer(path).unwrap(), new.pointer(path).unwrap());
    }
    assert_eq!(
        new["Children"][0]["Children"][0]["Properties"]["custom-task"],
        "keep"
    );
    assert_eq!(db.original(id).unwrap(), FIXTURE);
    assert_eq!(db.history(id).unwrap().len(), 1);
    assert!(matches!(
        db.edit_live(id, 1, edits(), lines(prediction())),
        Err(Error::Conflict)
    ));
    let restored = db.restore(id, 2, 1).unwrap();
    assert_eq!(db.document(id, restored).unwrap(), old);
    let redo = db.restore(id, restored, 2).unwrap();
    assert_eq!(db.document(id, redo).unwrap(), new);
}
#[test]
fn changed_container_or_protected_tail_rolls_back_all_preceding_rows() {
    let (db, id) = open();
    let old = db.document(id, 1).unwrap();
    for (path, value) in [
        ("/0/scope/2/2", json!(3)),
        ("/2/scope/0/1", json!("moved")),
        ("/2/id", json!("other")),
    ] {
        let mut predicted = prediction();
        *predicted.pointer_mut(path).unwrap() = value;
        assert!(db.edit_live(id, 1, edits(), lines(predicted)).is_err());
    }
    for path in [vec![0, 0, 0], vec![1, 0], vec![2, 1], vec![3, 0]] {
        let mut invalid = edits();
        invalid.push(Edit::Text {
            path,
            text: "不可写".into(),
        });
        assert!(db.edit_live(id, 1, invalid, lines(prediction())).is_err());
    }
    assert_eq!(db.document(id, 1).unwrap(), old);
    assert!(db.history(id).unwrap().is_empty());
}
