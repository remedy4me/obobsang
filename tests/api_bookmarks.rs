use obobsang::Store;
use serde_json::{Value, json};
use std::fs;

const PANEL: &str = "/api/bookmark/getBookmark";
const LABELS: &str = "/api/attr/getBookmarkLabels";
const BOOK: &str = "20261027110000-box0001";
const DOC: &str = "20261027110100-doc0001";
const P: &str = "20261027110101-para001";
const H: &str = "20261027110102-head001";
const Q: &str = "20261027110103-para002";
const OTHER: &str = "20261027110104-doc0002";

fn document(children: Value) -> Value {
    json!({"Type":"NodeDocument","ID":DOC,"Spec":"2","Properties":{"id":DOC,"title":"A &amp; B","type":"doc"},"Children":children})
}

fn data(store: &Store, route: &str) -> Value {
    let mut result = store.api(route, &json!({"ignored":true}));
    assert_eq!(result["code"], 0, "{result}");
    result["data"].take()
}

#[test]
fn native_panel_shape_heading_parent_and_lexical_order() {
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("data");
    let book = source.join(BOOK);
    fs::create_dir_all(book.join(".siyuan")).unwrap();
    fs::write(book.join(".siyuan/conf.json"), r#"{"name":"native"}"#).unwrap();
    let mut root = document(json!([
        {"Type":"NodeHeading","ID":H,"HeadingLevel":1,"Properties":{"bookmark":"a &amp; b","name":"A &amp; &lt;B&gt;","fold":"1"},"Children":[{"Type":"NodeText","Data":"章节"}]},
        {"Type":"NodeParagraph","ID":P,"Properties":{"bookmark":"a &amp; b","updated":"20261110110000"},"Children":[{"Type":"NodeText","Data":"Hi <&> "},{"Type":"NodeTextMark","TextMarkType":"strong","TextMarkTextContent":"A &amp; B"}]},
        {"Type":"NodeParagraph","ID":Q,"Properties":{"bookmark":""},"Children":[]}
    ]));
    root["Properties"]["bookmark"] = json!("a &amp; b");
    root["Properties"]["tags"] = json!("X &amp; Y,测试");
    fs::write(book.join(format!("{DOC}.sy")), root.to_string()).unwrap();
    let file = tmp.path().join("db");
    Store::open(&file)
        .unwrap()
        .import_workspace(&source)
        .unwrap();
    let store = Store::read_only(&file).unwrap();
    let panel = data(&store, PANEL);
    assert_eq!(data(&store, LABELS), json!(["a &amp; b"]));
    assert_eq!(panel[0]["name"], "");
    assert_eq!(panel[0]["blocks"][0]["id"], Q);
    assert_eq!(panel[1]["name"], "a & b");
    assert_eq!(panel[1]["type"], "bookmark");
    assert_eq!(panel[1]["depth"], 0);
    assert_eq!(panel[1]["count"], 3);
    let blocks = &panel[1]["blocks"];
    assert_eq!(blocks[0]["id"], DOC);
    assert_eq!(blocks[0]["content"], "A & B");
    assert_eq!(blocks[0]["fcontent"], "A &amp; B");
    assert_eq!(blocks[0]["tag"], "#X &amp; Y# #测试#");
    assert_eq!(blocks[0]["parentID"], "");
    assert_eq!(blocks[0]["sort"], 0);
    assert_eq!(
        blocks[1],
        json!({
            "box":BOOK,"path":format!("/{DOC}.sy"),"hPath":"/A &amp; B","id":P,"rootID":DOC,"parentID":H,
            "name":"","alias":"","memo":"","tag":"","content":"Hi&nbsp;&lt;&amp;&gt;&nbsp;<span data-type=\"strong\">A &amp; B</span>",
            "fcontent":"","markdown":"Hi <&> **A &amp; B**","folded":false,"type":"NodeParagraph","subType":"",
            "refText":"","refs":null,"defID":"","defPath":"","ial":{"bookmark":"a &amp; b","id":P,"updated":"20261110110000"},
            "children":null,"depth":1,"count":0,"refCount":0,"sort":10,"created":"20261027110101","updated":"20261110110000",
            "riffCardID":"","riffCard":null
        })
    );
    assert_eq!(blocks[2]["subType"], "h1");
    assert_eq!(blocks[2]["markdown"], "# 章节");
    assert_eq!(blocks[2]["name"], "A &amp; &lt;B&gt;");
    assert_eq!(blocks[2]["content"], "A &amp;amp; &amp;lt;B&amp;gt;");
    assert_eq!(blocks[2]["folded"], false);
}

#[test]
fn empty_trash_nonblocks_custom_children_and_missing_indexes_are_excluded() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("db");
    let mut store = Store::open(&file).unwrap();
    for route in [PANEL, LABELS] {
        assert_eq!(data(&store, route), json!([]));
    }
    let root = document(json!([
        {"Type":"NodeParagraph","ID":P,"Properties":{"bookmark":"live"},"Children":[{"Type":"NodeText","ID":H,"Properties":{"bookmark":"inline"},"Data":"example"}]},
        {"Type":"NodeParagraph","ID":"broken","Properties":{"bookmark":"invalid"}},
        {"Type":"NodeCustomBlock","ID":Q,"Children":[{"Type":"NodeParagraph","ID":OTHER,"Properties":{"bookmark":"private"}}]},
        {"Type":"NodeTableRow","ID":"20261027110105-hidden1","Properties":{"bookmark":"row"}},
        {"Type":"NodeParagraph","ID":"20261027110106-hidden2","Properties":{"bookmark":"unindexed"}}
    ]));
    let note = store
        .import(
            1,
            vec![
                root.to_string()
                    .replace("\"bookmark\"", "\"book\\u006dark\""),
            ],
        )
        .unwrap()[0];
    rusqlite::Connection::open(&file)
        .unwrap()
        .execute(
            "DELETE FROM source_blocks WHERE block='20261027110106-hidden2'",
            [],
        )
        .unwrap();
    assert_eq!(data(&store, LABELS), json!(["live"]));
    assert_eq!(data(&store, PANEL).as_array().unwrap().len(), 1);
    store
        .trash(note, store.get(note).unwrap().revision, true)
        .unwrap();
    for route in [PANEL, LABELS] {
        assert_eq!(data(&store, route), json!([]));
    }
}

#[test]
fn raw_ial_labels_and_group_names_have_distinct_escaping() {
    let mut store = Store::open(":memory:").unwrap();
    let root = document(json!([
        {"Type":"NodeParagraph","ID":P,"Properties":{"bookmark":"A &amp;amp; {x}_esc_newline_"},"Children":[{"Type":"NodeTextMark","TextMarkType":"tag","TextMarkTextContent":"A &amp; B"}]},
        {"Type":"NodeParagraph","ID":Q,"Properties":{"bookmark":"A &amp;amp; &#123;x&#125;_esc_newline_"}}
    ]));
    store.import(1, vec![root.to_string()]).unwrap();
    assert_eq!(
        data(&store, LABELS),
        json!(["A &amp;amp; &#123;x&#125;_esc_newline_"])
    );
    let panel = data(&store, PANEL);
    assert_eq!(panel[0]["count"], 2);
    assert_eq!(panel[0]["name"], "A &amp; {x}\n");
    let p = &panel[0]["blocks"][0];
    assert_eq!(p["ial"]["bookmark"], "A &amp;amp; &#123;x&#125;\n");
    assert_eq!(
        p["content"],
        "\u{200b}<span data-type=\"tag\">\u{2060}A &amp; B</span>\u{200b}"
    );
    assert_eq!(p["tag"], "#A &amp; B#");
}

#[test]
fn container_first_leaf_and_nested_paragraph() {
    let mut store = Store::open(":memory:").unwrap();
    let root = document(
        json!([{"Type":"NodeList","ID":H,"Properties":{"bookmark":"list"},"ListData":{"Typ":0},"Children":[
            {"Type":"NodeListItem","ID":P,"ListData":{"Typ":0},"Children":[
                {"Type":"NodeParagraph","ID":Q,"Properties":{"bookmark":"list"},"Children":[{"Type":"NodeText","Data":"X & Y"}]}
            ]}
        ]}]),
    );
    store.import(1, vec![root.to_string()]).unwrap();
    let panel = data(&store, PANEL);
    let blocks = &panel[0]["blocks"];
    assert_eq!(blocks[0]["fcontent"], "X &amp; Y");
    assert_eq!(blocks[0]["markdown"], "- X & Y");
    assert_eq!(blocks[0]["subType"], "u");
    assert_eq!(blocks[1]["parentID"], P);
}

#[test]
fn unsupported_panel_fails_explicitly_but_label_list_remains_available() {
    let mut store = Store::open(":memory:").unwrap();
    let root =
        document(json!([{"Type":"NodeAttributeView","ID":P,"Properties":{"bookmark":"database"}}]));
    store.import(1, vec![root.to_string()]).unwrap();
    let result = store.api(PANEL, &json!({}));
    assert_eq!(result["code"], -1);
    assert!(result["data"].is_null());
    assert!(
        result["msg"]
            .as_str()
            .unwrap()
            .contains("getBookmarkLabels")
    );
    assert_eq!(data(&store, LABELS), json!(["database"]));
}

#[test]
fn bookmark_headings_keep_text_without_external_style_or_unsupported_links() {
    let mut db = Store::open(":memory:").unwrap();
    let root = document(json!([{
        "Type":"NodeHeading","ID":H,"HeadingLevel":2,
        "Properties":{"bookmark":"read","style":"background-image: url(https://example.invalid/pic);"},
        "Children":[{"Type":"NodeTextMark","TextMarkType":"a","TextMarkTextContent":"说明",
            "TextMarkAHref":"file:///tmp/example"}]
    }]));
    db.import(1, vec![root.to_string()]).unwrap();
    let panel = data(&db, PANEL);
    let item = &panel[0]["blocks"][0];
    assert_eq!(item["content"], r#"<span data-type="a">说明</span>"#);
    assert_eq!(item["markdown"], "## 说明");
}
