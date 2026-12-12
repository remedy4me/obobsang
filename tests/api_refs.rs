use obobsang::{Error, Store};
use serde_json::{Value, json};
use std::fs;

const DOC: &str = "20261212000000-doc0001";
const BLOCK: &str = "20261212000001-para001";
const OTHER: &str = "20261212000002-para002";
const SRC: &str = "20261212000003-doc0002";
const SOURCE: &str = "20261212000004-para003";
const MISSING: &str = "20261212000005-para004";

fn reference(id: &str) -> Value {
    json!({"Type":"NodeTextMark","TextMarkType":"block-ref","TextMarkBlockRefSubtype":"s",
        "TextMarkBlockRefID":id,"TextMarkTextContent":"A &amp; B"})
}
fn document(id: &str, children: Value) -> String {
    json!({"Type":"NodeDocument","ID":id,"Spec":"2","Properties":{"title":id},"Children":children})
        .to_string()
}
fn destination() -> String {
    document(
        DOC,
        json!([
            {"Type":"NodeParagraph","ID":BLOCK,"Children":[{"Type":"NodeText","Data":"目标"}]},
            {"Type":"NodeParagraph","ID":OTHER,"Children":[]}
        ]),
    )
}
fn ids(store: &Store, id: &str) -> Value {
    let answer = store.api("/api/block/getRefIDs", &json!({"id":id}));
    assert_eq!(answer["code"], 0, "{answer}");
    answer["data"].clone()
}
#[test]
fn distinguish_occurrences_from_merged_backlinks_and_find_missing_targets() {
    let mut store = Store::open(":memory:").unwrap();
    let docs=store.import(1,vec![destination(),document(SRC,json!([
        {"Type":"NodeParagraph","ID":SOURCE,"Children":[
            {"Type":"NodeText","Data":"context "},reference(BLOCK),reference(OTHER),reference(BLOCK),reference(MISSING)
        ]}
    ]))]).unwrap();
    let rows = store.references(docs[1], 1).unwrap();
    assert_eq!(rows.items.len(), 4);
    assert!(!rows.truncated);
    let first = &rows.items[0];
    assert!(!first.incoming && !first.in_title);
    assert_eq!(first.source_block, SOURCE);
    assert_eq!(first.target, Some(docs[0]));
    assert_eq!(first.target_block, BLOCK);
    assert_eq!(first.text, "A & B");
    assert!(first.context.starts_with("context A & B"));
    assert!(rows.items[3].target.is_none());
    let back = store.references(docs[0], 1).unwrap();
    assert_eq!(back.items.len(), 3);
    assert!(back.items.iter().all(|r| r.incoming && r.source == docs[1]));
    assert_eq!(
        ids(&store, DOC),
        json!({"refDefs":[{"refID":SOURCE,"defIDs":[BLOCK,OTHER]}],"originalRefBlockIDs":{}})
    );
    assert_eq!(
        ids(&store, BLOCK)["refDefs"],
        json!([{"refID":SOURCE,"defIDs":[BLOCK]}])
    );
    assert_eq!(ids(&store, MISSING)["refDefs"], json!([]));
    let kramdown = store.api("/api/block/getBlockKramdown", &json!({"id":SOURCE}));
    assert!(
        kramdown["data"]["kramdown"]
            .as_str()
            .unwrap()
            .contains("A &amp; B")
    );
    let label = store.api("/api/block/getRefText", &json!({"id":SOURCE}));
    assert_eq!(
        label["data"],
        "context A &amp; BA &amp; BA &amp; BA &amp; B"
    );
    store.trash(docs[0], 1, true).unwrap();
    assert!(
        store
            .references(docs[1], 1)
            .unwrap()
            .items
            .iter()
            .all(|r| r.target.is_none())
    );
    assert!(matches!(store.references(docs[0], 1), Err(Error::Conflict)));
    assert_eq!(ids(&store, BLOCK)["refDefs"], json!([]));
}

#[test]
fn pure_first_paragraph_uses_parent_in_api_but_desktop_jumps_to_paragraph() {
    let mut store = Store::open(":memory:").unwrap();
    let docs = store
        .import(
            1,
            vec![
                destination(),
                document(
                    SRC,
                    json!([
                        {"Type":"NodeParagraph","ID":SOURCE,"Children":[reference(BLOCK)]}
                    ]),
                ),
            ],
        )
        .unwrap();
    assert_eq!(
        ids(&store, BLOCK),
        json!({"refDefs":[{"refID":SRC,"defIDs":[BLOCK]}],"originalRefBlockIDs":{(SRC):SOURCE}})
    );
    assert_eq!(
        store.api("/api/block/getDocInfo", &json!({"id":DOC}))["data"]["refIDs"],
        json!([SRC])
    );
    assert_eq!(
        store.references(docs[0], 1).unwrap().items[0].source_block,
        SOURCE
    );
}

#[test]
fn title_and_first_paragraph_remain_distinct_on_read_only_database() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("fixture.sqlite");
    let mut store = Store::open(&path).unwrap();
    let rich = json!({"Type":"NodeDocument","ID":SRC,"Spec":"7",
        "DocumentTitle":{"spec":1,"format":"inline-ast","content":json!([reference(BLOCK)]).to_string()},
        "Properties":{"title":"A &amp; B"},
        "Children":[{"Type":"NodeParagraph","ID":SOURCE,"Children":[reference(BLOCK)]}]});
    let docs = store
        .import(1, vec![destination(), rich.to_string()])
        .unwrap();
    drop(store);
    let before = fs::read(&path).unwrap();
    let db = Store::read_only(&path).unwrap();
    let back = db.references(docs[0], 1).unwrap();
    assert_eq!(back.items.len(), 2);
    assert!(back.items[0].in_title);
    assert!(!back.items[1].in_title);
    assert_eq!(back.items[0].source_block, SRC);
    assert_eq!(back.items[1].source_block, SOURCE);
    assert_eq!(ids(&db, DOC)["refDefs"].as_array().unwrap().len(), 2);
    assert_eq!(ids(&db, DOC)["originalRefBlockIDs"], json!({}));
    assert_eq!(before, fs::read(&path).unwrap());
}

#[test]
fn ui_limit_is_signalled_and_api_still_returns_complete_unique_edges() {
    let mut store = Store::open(":memory:").unwrap();
    let mut nodes = vec![json!({"Type":"NodeText","Data":"开头"})];
    nodes.extend((0..510).map(|_| reference(BLOCK)));
    let docs = store
        .import(
            1,
            vec![
                destination(),
                document(
                    SRC,
                    json!([
                        {"Type":"NodeParagraph","ID":SOURCE,"Children":nodes}
                    ]),
                ),
            ],
        )
        .unwrap();
    let page = store.references(docs[0], 1).unwrap();
    assert!(page.truncated);
    assert_eq!(page.items.len(), 500);
    assert_eq!(
        ids(&store, DOC)["refDefs"],
        json!([{"refID":SOURCE,"defIDs":[BLOCK]}])
    );
}

#[test]
fn different_workspaces_never_resolve_each_others_references() {
    let temp = tempfile::tempdir().unwrap();
    let mut db = Store::open(":memory:").unwrap();
    let mut notes = vec![];
    for (key, raw) in [
        (DOC, destination()),
        (
            SRC,
            document(
                SRC,
                json!([
                    {"Type":"NodeParagraph","ID":SOURCE,"Children":[reference(BLOCK)]}
                ]),
            ),
        ),
    ] {
        let book = temp.path().join(key);
        fs::create_dir_all(book.join(".siyuan")).unwrap();
        fs::write(book.join(".siyuan/conf.json"), r#"{"name":"book"}"#).unwrap();
        fs::write(book.join(format!("{key}.sy")), raw).unwrap();
        let report = db.import_workspace(&book).unwrap();
        notes.push(db.tree(report.books[0]).unwrap()[0].id);
    }
    assert_eq!(ids(&db, DOC)["refDefs"], json!([]));
    assert!(db.references(notes[0], 1).unwrap().items.is_empty());
    assert_eq!(db.references(notes[1], 1).unwrap().items[0].target, None);
}
