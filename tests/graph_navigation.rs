use obobsang::{Store, book_state::Change, search::Sessions};
use serde_json::{Value, json};
use std::{fs, path::Path};

const BOX: &str = "20260301110000-box0001";
const OTHER: &str = "20260301110000-box0002";
const TARGET: &str = "20260301110000-doc0001";
const CHILD: &str = "20260301110001-para001";
const SOURCE: &str = "20260301110002-doc0002";
const LIST: &str = "/api/ref/getBacklink2";
const GLOBAL: &str = "/api/ref/getGlobalBacklinks";
const REF: &str = "/api/search/searchRefBlock";

fn seed(dir: &Path, count: usize) {
    for (folder, root, title) in [(BOX, TARGET, "项目文档"), (OTHER, SOURCE, "来源记录")] {
        let path = dir.join(folder);
        fs::create_dir_all(path.join(".siyuan")).unwrap();
        fs::write(
            path.join(".siyuan/conf.json"),
            json!({"name":title}).to_string(),
        )
        .unwrap();
        let children = if folder == BOX {
            vec![
                json!({"ID":CHILD,"Type":"NodeHeading","HeadingLevel":1,"Children":[{"Type":"NodeText","Data":"标题"}]}),
            ]
        } else {
            let mut rows=(0..count).map(|i|{
                let link=json!({"Type":"NodeTextMark","TextMarkType":"block-ref","TextMarkBlockRefID":CHILD,"TextMarkBlockRefSubtype":"s","TextMarkTextContent":format!("锚{i}")});
                json!({"ID":format!("20260301110003-{i:07}"),"Type":"NodeParagraph","Properties":{"memo":"memoSecret"},"Children":[link,link]})
            }).collect::<Vec<_>>();
            rows.push(json!({"ID":"20260301110004-para003","Type":"NodeParagraph","Children":[{"Type":"NodeText","Data":"项目文档 未链接"}]}));
            for (i, mark) in ["code", "a", "inline-math"].iter().enumerate() {
                rows.push(json!({"ID":format!("20260301110005-para04{i}"),"Type":"NodeParagraph","Children":[{"Type":"NodeTextMark","TextMarkType":mark,"TextMarkTextContent":"项目文档"}]}));
            }
            rows
        };
        let doc = json!({"ID":root,"Type":"NodeDocument","Spec":"2","Properties":{"title":title,"updated":"20260301110000"},"Children":children});
        fs::write(path.join(format!("{root}.sy")), doc.to_string()).unwrap();
    }
}
fn call(db: &Store, path: &str, body: Value) -> Value {
    let mut out = db.api(path, &body);
    assert_eq!(out["code"], 0, "{out}");
    if body["k"] != "memoSecret" {
        assert!(!out.to_string().contains("memoSecret"));
    }
    out["data"].take()
}
#[test]
fn global_snapshot_and_revision_paging_preserve_reader_privacy() {
    let tmp = tempfile::tempdir().unwrap();
    seed(tmp.path(), 61);
    let mut db = Store::open(":memory:").unwrap();
    let report = db.import_workspace(tmp.path()).unwrap();
    let list = json!({"id":TARGET,"k":"","mk":""});
    let first = call(&db, LIST, list.clone());
    assert_eq!(first["linkRefsCount"], 61);
    assert_eq!(first["backlinks"][0]["count"], 61);
    assert_eq!(first["mentionsCount"], 1);
    let mut resume = list.clone();
    resume["knownRevision"] = first["revision"].clone();
    assert_eq!(call(&db, LIST, resume.clone())["unchanged"], true);
    assert_eq!(
        call(
            &db,
            LIST,
            json!({"id":TARGET,"k":"","mk":"","containChildren":false})
        )["linkRefsCount"],
        0
    );
    let mut page = json!({"id":TARGET,"sort":1,"containChildren":true});
    let first = call(&db, GLOBAL, page.clone());
    assert_eq!(first["total"], 61);
    assert_eq!(first["items"][0]["anchor"], "锚0");
    assert_eq!(first["items"].as_array().unwrap().len(), 50);
    page["snapshot"] = first["snapshot"].clone();
    page["offset"] = json!(50);
    let tail = call(&db, GLOBAL, page.clone());
    assert_eq!(tail["items"].as_array().unwrap().len(), 11);
    assert_eq!(tail["items"][0]["anchor"], "锚50");
    page["anchorID"] = first["items"][1]["id"].clone();
    assert_eq!(call(&db, GLOBAL, page.clone())["offset"], 0);
    let mut changed = page.clone();
    changed["sort"] = json!(2);
    assert_eq!(call(&db, GLOBAL, changed)["expired"], true);
    let catalog = db.book_catalog().unwrap();
    let other = catalog
        .books
        .iter()
        .find(|b| b.folder.as_deref() == Some(OTHER))
        .unwrap();
    assert!(report.books.contains(&other.id));
    db.change_book(other.id, &catalog.stamp, Change::Close)
        .unwrap();
    assert_eq!(call(&db, GLOBAL, page)["expired"], true);
    let modified = call(&db, LIST, resume);
    assert_eq!(modified["unchanged"], false);
    assert_eq!(modified["linkRefsCount"], 0);
    assert_eq!(modified["mentionsCount"], 0);
    let graph = call(&db, "/api/graph/getGraph", json!({"conf":{}}));
    assert!(!graph.to_string().contains(OTHER));
    assert!(
        !call(
            &db,
            REF,
            json!({"rootID":TARGET,"id":CHILD,"k":"来源","beforeLen":12})
        )
        .to_string()
        .contains(OTHER)
    );
}
#[test]
fn graph_and_reference_search_are_read_only_and_reject_bad_input() {
    let tmp = tempfile::tempdir().unwrap();
    seed(tmp.path(), 1);
    let mut db = Store::open(":memory:").unwrap();
    db.import_workspace(tmp.path()).unwrap();
    let graph = call(
        &db,
        "/api/graph/getGraph",
        json!({"conf":{"type":{"paragraph":true,"heading":true},"d3":{"arrow":false}}}),
    );
    let links = graph["links"].as_array().unwrap();
    assert!(
        links
            .iter()
            .any(|edge| edge["ref"] == true && edge["to"] == TARGET)
    );
    assert!(links.iter().all(|edge| edge["arrows"].is_null()));
    let found = call(
        &db,
        REF,
        json!({"rootID":TARGET,"id":CHILD,"k":"来源记录","beforeLen":12,"exactDocTitle":true}),
    );
    assert_eq!(found["newDoc"], false);
    assert_eq!(found["blocks"][0]["id"], SOURCE);
    let invalid = db.api(
        "/api/graph/getGraph",
        &json!({"reqId":5,"conf":{"dailyNote":"yes"}}),
    );
    assert_eq!(invalid["code"], -1);
    assert_eq!(invalid["data"], json!({"reqId":5}));
    let bad = json!({"id":TARGET,"k":"","mk":"","sourceFilter":{"database":{"avID":"x"}}});
    assert_ne!(db.api(LIST, &bad)["code"], 0);
    for kw in [
        "memoSecret",
        "' OR 1=1 --",
        "https://example.org/",
        "/etc/passwd",
    ] {
        assert_eq!(
            call(
                &db,
                REF,
                json!({"id":CHILD,"rootID":TARGET,"k":kw,"beforeLen":12})
            )["blocks"],
            json!([])
        );
    }
}
#[test]
fn local_navigation_is_scoped_and_tracks_external_trash() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("data");
    seed(&data, 1);
    let path = tmp.path().join("notes.sqlite");
    let mut db = Store::open(&path).unwrap();
    let first = db.import_workspace(&data).unwrap();
    // A different imported workspace contains the same text and a dangling
    // reference to the first workspace. Neither may leak into navigation.
    let foreign = tmp.path().join("foreign").join(OTHER);
    fs::create_dir_all(foreign.join(".siyuan")).unwrap();
    fs::write(foreign.join(".siyuan/conf.json"), r#"{"name":"隔离"}"#).unwrap();
    let outside = "20260301110000-doc0099";
    let raw = fs::read_to_string(data.join(OTHER).join(format!("{SOURCE}.sy"))).unwrap();
    fs::write(
        foreign.join(format!("{outside}.sy")),
        raw.replace(SOURCE, outside),
    )
    .unwrap();
    db.import_workspace(foreign.parent().unwrap()).unwrap();
    let target = first
        .books
        .iter()
        .find_map(|id| {
            db.tree(*id)
                .unwrap()
                .into_iter()
                .find(|d| d.title == "项目文档")
        })
        .unwrap()
        .id;
    let source = first
        .books
        .iter()
        .find_map(|id| {
            db.tree(*id)
                .unwrap()
                .into_iter()
                .find(|d| d.title == "来源记录")
        })
        .unwrap()
        .id;
    let readers = Sessions::default();
    let reader = readers.open("one").unwrap();
    let query = |mentions| {
        reader
            .query(
                &path,
                &json!({"navigation":true,"note":target,"mentions":mentions}),
            )
            .unwrap()
    };
    let links = query(false);
    assert_eq!(links["total"], 1);
    assert_eq!(links["items"][0]["note"], source);
    assert_eq!(query(true)["items"][0]["block"], "20260301110004-para003");
    db.trash(source, db.get(source).unwrap().revision, true)
        .unwrap();
    assert_eq!(query(false)["total"], 0);
    assert_eq!(query(true)["total"], 0);
    readers.close("one");
}
#[test]
fn explicit_title_search_can_find_old_notes_beyond_the_default_graph() {
    let mut db = Store::open(":memory:").unwrap();
    let notes=(0..405).map(|i|json!({"ID":format!("doc-{i}"),"Type":"NodeDocument","Properties":{"title":format!("记录{i}")},"Spec":"2","Children":[]}).to_string()).collect();
    db.import(1, notes).unwrap();
    let page = db.global_graph(1, true).unwrap();
    assert!(page.nodes_truncated);
    assert_eq!(page.nodes.len(), 400);
    let hidden = db
        .tree(1)
        .unwrap()
        .into_iter()
        .find(|n| !page.nodes.iter().any(|d| d.id == n.id))
        .unwrap();
    let found = db.global_graph_filter(1, true, &hidden.title).unwrap();
    assert!(found.nodes.iter().any(|n| n.id == hidden.id));
    assert!(!found.truncated);
}

#[test]
fn desktop_graph_navigates_short_ids_in_standalone_imports() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("notes.sqlite");
    let mut db = Store::open(&path).unwrap();
    let docs = [
        json!({"ID":"test-c","Children":[{"Type":"NodeParagraph","ID":"mention-p","Children":[{"Type":"NodeText","Data":"提及 test-b 的文字"}]}]}),
        json!({"ID":"test-a","Children":[{"Type":"NodeParagraph","ID":"source-p","Children":[{"Type":"NodeTextMark","TextMarkType":"block-ref","TextMarkBlockRefID":"target-p","TextMarkTextContent":"指向段落"}]}]}),
        json!({"ID":"test-b","Children":[{"Type":"NodeParagraph","ID":"target-p","Children":[{"Type":"NodeText","Data":"目标段落"}]}]}),
    ];
    let ids = db
        .import(
            1,
            docs.into_iter()
                .map(|mut doc| {
                    doc["Type"] = json!("NodeDocument");
                    doc["Spec"] = json!("2");
                    doc.to_string()
                })
                .collect(),
        )
        .unwrap();
    let reader = Sessions::default().open("test").unwrap();
    for (mentions, children, expected) in [
        (false, true, "source-p"),
        (false, false, ""),
        (true, true, "mention-p"),
    ] {
        let request =
            json!({"navigation":true,"note":ids[2],"mentions":mentions,"children":children});
        let data = reader.query(&path, &request).unwrap();
        assert_eq!(
            data["items"][0]["block"].as_str().unwrap_or_default(),
            expected
        );
    }
}
