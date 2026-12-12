use obobsang::{Store, book_state::Change};
use serde_json::{Value, json};
use std::{fs, path::Path};
use tempfile::tempdir;

const DOC: &str = "20261027110100-doc0001";
const BOX: &str = "20261027110000-box0001";
const OTHER: &str = "20261027110000-box0002";
const SOURCE: &str = "20261027110200-doc0002";
const LINK: &str = "20261027110201-para006";
const MENTION: &str = "20261027110202-para007";
const PAGE: &str = "/api/filetree/getDoc";
const CONTEXT: &str = "/api/ref/getBacklinkDoc";
const UNLINKED: &str = "/api/ref/getBackmentionDoc";
const GLOBAL: &str = "/api/ref/getGlobalBacklinks";
const LOAD: &str = "/api/ref/getGlobalBacklinkContexts";

fn key(n: usize) -> String {
    format!("20261027111000-{n:07}")
}
fn seed(folder: &Path, book: &str, id: &str, title: &str, nodes: Vec<Value>) {
    let root = folder.join(book);
    fs::create_dir_all(root.join(".siyuan")).unwrap();
    fs::write(
        root.join(".siyuan/conf.json"),
        json!({"name":title}).to_string(),
    )
    .unwrap();
    fs::write(
        root.join(format!("{id}.sy")),
        json!({"Type":"NodeDocument","ID":id,"Spec":"2",
        "Properties":{"title":title,"id":id,"custom-sy-heading-number":"true"},"Children":nodes})
        .to_string(),
    )
    .unwrap();
}
fn fixture(folder: &Path) {
    let nodes=(0..230).map(|i|{
        let mut block=json!({"ID":key(i),"Type":"NodeParagraph","Properties":{"id":key(i)},"Children":[{"Type":"NodeText","Data":format!("文本{i}<script>")}]});
        if i==2||i==5{
            block["Type"]=json!("NodeHeading");
            block["HeadingLevel"]=json!(1);
            if i==2{block["Properties"]["fold"]=json!("1")}
        }
        block
    }).collect();
    seed(folder, BOX, DOC, "项目文档", nodes);
    seed(
        folder,
        OTHER,
        SOURCE,
        "引用文档",
        vec![
            json!({"ID":LINK,"Type":"NodeParagraph","Properties":{"memo":"private memo"},"Children":[
                {"Type":"NodeText","Data":"参考 <img> & "},
                {"Type":"NodeTextMark","TextMarkType":"block-ref","TextMarkBlockRefID":key(1),"TextMarkBlockRefSubtype":"s","TextMarkTextContent":"锚点"}
            ]}),
            json!({"ID":MENTION,"Type":"NodeParagraph","Children":[{"Type":"NodeText","Data":"项目文档 尚未链接"}]}),
        ],
    );
}

fn call(db: &Store, path: &str, body: Value) -> Value {
    let mut v = db.api(path, &body);
    assert_eq!(v["code"], 0, "{path} {body} {v}");
    v["data"].take()
}
#[test]
fn editor_windows_follow_ast_cursor_and_inclusive_dynamic_ranges() {
    let t = tempdir().unwrap();
    fixture(t.path());
    let mut db = Store::open(":memory:").unwrap();
    db.import_workspace(t.path()).unwrap();
    let page = call(
        &db,
        PAGE,
        json!({"id":DOC,"size":1,"includeDocInfo":true,"reqId":2}),
    );
    assert_eq!(page["reqId"], 2);
    assert_eq!(page["blockCount"], 230);
    assert_eq!(page["docInfo"]["refIDs"], json!([LINK]));
    assert_eq!(page["scroll"], true);
    assert_eq!(page["headingNumbers"][key(5)], "2");
    let html = page["content"].as_str().unwrap();
    assert_eq!(html.matches("data-node-index=").count(), 3);
    assert!(html.contains("refcount=\"1\""));
    assert!(!html.contains("<script>"));
    let lower = call(&db, PAGE, json!({"id":key(2),"mode":2,"size":0}));
    let html = lower["content"].as_str().unwrap();
    assert!(html.contains(&key(5)));
    assert!(html.contains("data-node-index=\"6\""));
    assert!(!html.contains(&key(3)));
    assert!(lower["headingNumbers"].is_null());
    let page = call(&db, PAGE, json!({"id":DOC,"startID":key(1),"endID":key(5)}));
    assert_eq!(
        page["content"]
            .as_str()
            .unwrap()
            .matches("data-node-index=")
            .count(),
        3
    );
    let focused = call(&db, PAGE, json!({"id":key(3),"query":"文本3"}));
    assert_eq!(focused["parent2ID"], key(2));
    assert_eq!(focused["keywords"], json!(["文本3"]));
    assert!(
        focused["content"]
            .as_str()
            .unwrap()
            .contains("data-type=\"search-mark\"")
    );
    let end = call(&db, PAGE, json!({"id":DOC,"mode":4,"size":0}));
    assert_eq!(end["eof"], true);
    assert!(end["content"].as_str().unwrap().contains(&key(229)));
    for bad in [
        json!({"id":DOC,"mode":7}),
        json!({"id":DOC,"index":-1}),
        json!({"id":DOC,"size":999999999}),
        json!({"id":DOC,"query":"DROP TABLE","queryMethod":2}),
        json!({"id":DOC,"startID":key(1)}),
        json!({"id":DOC,"notebook":OTHER}),
    ] {
        assert_ne!(db.api(PAGE, &bad)["code"], 0);
    }
}

#[test]
fn hashes_snapshots_and_live_access_checks_use_the_readers_active_scope() {
    let t = tempdir().unwrap();
    fixture(t.path());
    let path = t.path().join("db.sqlite");
    let mut writer = Store::open(&path).unwrap();
    writer.import_workspace(t.path()).unwrap();
    let db = Store::read_only(&path).unwrap();
    let mut request = json!({"defID":DOC,"refTreeID":SOURCE,"keyword":"参考"});
    let links = call(&db, CONTEXT, request.clone());
    assert!(!links.to_string().contains("private memo"));
    let first = &links["backlinks"][0];
    assert_eq!(first["id"], LINK);
    assert!(first["dom"].as_str().unwrap().contains("search-mark"));
    assert!(first["dom"].as_str().unwrap().contains("&lt;img&gt;"));
    assert!(first["revision"].as_str().unwrap().starts_with("bci1:"));
    request["knownRevision"] = links["revision"].clone();
    let same = call(&db, CONTEXT, request.clone());
    assert_eq!(same["unchanged"], true);
    assert!(same["backlinks"].is_null());
    let mentions = call(
        &db,
        UNLINKED,
        json!({"defID":DOC,"refTreeID":SOURCE,"keyword":""}),
    );
    assert_eq!(mentions["backmentions"][0]["id"], MENTION);
    assert_eq!(mentions["keywords"], json!(["项目文档"]));
    let mut q = json!({"id":DOC,"sort":1,"containChildren":true});
    q["snapshot"] = call(&db, GLOBAL, q.clone())["snapshot"].clone();
    q["ids"] = json!([LINK, LINK]);
    let contexts = call(&db, LOAD, q.clone());
    assert_eq!(contexts["items"].as_array().unwrap().len(), 1);
    assert_eq!(contexts["items"][0]["blockPaths"][0]["id"], SOURCE);
    assert!(!contexts.to_string().contains("private memo"));
    for invalid in [
        json!([MENTION]),
        json!([LINK, MENTION]),
        json!(vec![LINK; 21]),
    ] {
        let mut bad = q.clone();
        bad["ids"] = invalid;
        assert_ne!(db.api(LOAD, &bad)["code"], 0);
    }
    let mut stale = q.clone();
    stale["sort"] = json!(2);
    assert_eq!(call(&db, LOAD, stale), json!({"expired":true,"items":[]}));
    let books = writer.book_catalog().unwrap();
    let source = books
        .books
        .iter()
        .find(|b| b.folder.as_deref() == Some(OTHER))
        .unwrap();
    writer
        .change_book(source.id, &books.stamp, Change::Close)
        .unwrap();
    assert_eq!(call(&db, LOAD, q), json!({"expired":true,"items":[]}));
    let refreshed = call(&db, CONTEXT, request);
    assert_eq!(refreshed["unchanged"], false);
    assert_eq!(refreshed["backlinks"], json!([]));
    assert_ne!(db.api(PAGE, &json!({"id":LINK}))["code"], 0);
}

#[test]
fn no_embedded_queries_or_remote_media_and_no_cross_workspace_matches() {
    let t = tempdir().unwrap();
    let dir = t.path();
    seed(
        dir,
        BOX,
        DOC,
        "受保护",
        vec![
            json!({"Type":"NodeBlockQueryEmbed","ID":key(1),"Children":[{"Type":"NodeBlockQueryEmbedScript","Data":"SELECT 1"}]}),
            json!({"Type":"NodeParagraph","ID":key(2),"Children":[{"Type":"NodeImage","Data":"https://invalid.example/a"}]}),
        ],
    );
    let mut db = Store::open(":memory:").unwrap();
    db.import_workspace(dir).unwrap();
    for id in [DOC.to_owned(), key(1), key(2)] {
        assert_ne!(db.api(PAGE, &json!({"id":id}))["code"], 0);
    }
    let other = tempdir().unwrap();
    seed(
        other.path(),
        OTHER,
        SOURCE,
        "外部",
        vec![
            json!({"Type":"NodeParagraph","ID":LINK,"Children":[{"Type":"NodeTextMark","TextMarkType":"block-ref","TextMarkBlockRefID":DOC,"TextMarkBlockRefSubtype":"s","TextMarkTextContent":"不可见"}]}),
        ],
    );
    db.import_workspace(other.path()).unwrap();
    let context = call(
        &db,
        CONTEXT,
        json!({"defID":DOC,"refTreeID":SOURCE,"keyword":""}),
    );
    assert_eq!(context["backlinks"], json!([]));
}
