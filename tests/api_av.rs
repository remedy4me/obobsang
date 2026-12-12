//! Read the current AV under the same per-request visibility rules as notes.
use obobsang::{Store, av::CellEdit, book_state::Change};
use serde_json::{Value, json};
use std::{fs, path::Path};
use tempfile::tempdir;

const BOOK: &str = "20261027110000-box0001";
const OTHER: &str = "20261027110000-box0002";
const DOC: &str = "20261027110100-doc0001";
const BOUND: &str = "20261027110200-doc0002";
const AV: &str = "20240208155918-uylgwbj";
const CARRIER: &str = "20261027000000-avtab01";
const KEY: &str = "20240208155918-gex3vhc";
const TEXT: &str = "20240208160021-bpcl3hm";
const VIEW: &str = "20240208155918-7wjzu7p";
const FIRST: &str = "20240208155931-cr0e00b";
const SECOND: &str = "20240208160855-iv1fsnu";

fn av() -> Value {
    json!({"id":AV,"spec":17,"name":"书单","extension":"private",
        "keyValues":[{"key":{"id":KEY,"type":"block","name":"题名","extra":"private"},
            "values":[{"id":"20240208155932-xyjs1na","keyID":KEY,"type":"block","blockID":FIRST,"isDetached":true,"block":{"id":FIRST,"content":"三体"}},
            {"id":"20240208155932-xyjs1nb","keyID":KEY,"type":"block","blockID":SECOND,"block":{"id":BOUND,"content":"绑定文档"}}]},
            {"key":{"id":TEXT,"type":"text","name":"作者"},"values":[
            {"id":"20240208155932-xyjs1nc","keyID":TEXT,"type":"text","blockID":FIRST,"text":{"content":"刘慈欣"}}]}],
        "keyIDs":[KEY,TEXT],"views":[{"id":VIEW,"name":"本月","type":"table","itemIds":[FIRST,SECOND],
            "filters":[{"column":TEXT,"operator":"Contains","value":{"type":"text","text":{"content":"刘"}}}],
            "table":{"id":"20240208155918-j5lys77","columns":[{"id":KEY},{"id":TEXT,"hidden":true}]}}]})
}

fn seed(dir: &Path, doc: &Value) {
    for (folder, id, name) in [(BOOK, DOC, "载体"), (OTHER, BOUND, "绑定文档")] {
        let path = dir.join(folder);
        fs::create_dir_all(path.join(".siyuan")).unwrap();
        fs::write(
            path.join(".siyuan/conf.json"),
            json!({"name":name}).to_string(),
        )
        .unwrap();
        let mut note = json!({"ID":id,"Type":"NodeDocument","Spec":"2","Properties":{"id":id,"title":name},"Children":[]});
        if id == DOC {
            note["Children"] = json!([{"Type":"NodeAttributeView","ID":CARRIER,"AttributeViewID":AV,"AttributeViewType":"table",
                "Properties":{"id":CARRIER,"custom-sy-av-view":VIEW}}])
        } else {
            note["Properties"]["custom-avs"] = AV.into()
        }
        fs::write(path.join(format!("{id}.sy")), note.to_string()).unwrap();
    }
    fs::create_dir_all(dir.join("storage/av")).unwrap();
    fs::write(dir.join(format!("storage/av/{AV}.json")), doc.to_string()).unwrap();
}
fn request(db: &Store, op: &str, q: Value) -> Value {
    db.api(&format!("/api/av/{op}"), &q)
}
fn read(db: &Store, op: &str, q: Value) -> Value {
    let mut response = request(db, op, q);
    assert_eq!(response["code"], 0, "{op}: {response}");
    response["data"].take()
}
fn fixture(doc: &Value) -> Store {
    let temp = tempdir().unwrap();
    seed(temp.path(), doc);
    let mut db = Store::open(":memory:").unwrap();
    db.import_workspace(temp.path()).unwrap();
    db
}
#[test]
fn contract_projects_metadata_and_preserves_order_and_binding() {
    let db = fixture(&av());
    let result = read(&db, "getAttributeView", json!({"id":AV}));
    assert!(!result.to_string().contains("private"));
    assert_eq!(result["av"]["viewID"], VIEW);
    assert_eq!(result["av"]["customColors"], json!([]));
    let fields = read(
        &db,
        "getAttributeViewKeysByID",
        json!({"avID":AV,"keyIDs":[TEXT,KEY,TEXT]}),
    );
    assert_eq!(
        fields
            .as_array()
            .unwrap()
            .iter()
            .map(|k| k["id"].as_str().unwrap())
            .collect::<Vec<_>>(),
        [KEY, TEXT, TEXT]
    );
    assert_eq!(
        read(
            &db,
            "getAttributeViewFieldViews",
            json!({"avID":AV,"keyID":TEXT})
        )["views"][0]["hidden"],
        true
    );
    let rows = read(
        &db,
        "getAttributeViewPrimaryKeyValues",
        json!({"id":AV,"page":2,"pageSize":1}),
    );
    assert_eq!(rows["rows"]["values"][0]["blockID"], FIRST);
    assert_eq!(rows["total"], 2);
    let rows = read(
        &db,
        "getAttributeViewPrimaryKeyValues",
        json!({"id":AV,"keyword":"无"}),
    );
    assert_eq!(rows["total"], 0);
    assert!(rows["rows"].get("values").is_none());
    assert_eq!(
        read(
            &db,
            "getAttributeViewItemIDsByBoundIDs",
            json!({"avID":AV,"blockIDs":[BOUND,FIRST,DOC]})
        ),
        json!({BOUND:SECOND,FIRST:FIRST,DOC:""})
    );
    assert_eq!(
        read(
            &db,
            "getAttributeViewBoundBlockIDsByItemIDs",
            json!({"avID":AV,"itemIDs":[SECOND]})
        )[SECOND],
        BOUND
    );
    let row = read(&db, "getAttributeViewKeys", json!({"id":BOUND}));
    let cell = &row[0]["keyValues"][1]["values"][0];
    assert_eq!(cell["text"]["content"], "");
    assert_eq!(cell["blockID"], SECOND);
    assert!(cell["id"].as_str().unwrap().starts_with(&SECOND[..14]));
    assert_eq!(read(&db, "getAttributeView", json!({"id":AV})), result);
}

#[test]
fn private_reads_observe_current_edits_without_changing_the_snapshot() {
    let temp = tempdir().unwrap();
    let dir = temp.path().join("data");
    seed(&dir, &av());
    let path = temp.path().join("db");
    let mut writer = Store::open(&path).unwrap();
    let book = writer.import_workspace(&dir).unwrap().books[0];
    let db = Store::read_only(&path).unwrap();
    let file = writer
        .resources(book)
        .unwrap()
        .into_iter()
        .find(|r| r.path.ends_with(&format!("{AV}.json")))
        .unwrap();
    let status = || {
        read(
            &db,
            "getAttributeViewItemStatuses",
            json!({"id":AV,"itemIDs":[FIRST,SECOND,DOC]}),
        )
    };
    assert_eq!(
        status(),
        json!({FIRST:"visible",SECOND:"filtered",DOC:"itemNotFound"})
    );
    let target = || {
        read(
            &db,
            "getAttributeViewSearchTarget",
            json!({"id":CARRIER,"keywords":["刘"]}),
        )
    };
    assert_eq!(target()["matchedKeyID"], TEXT);
    assert_eq!(
        read(
            &db,
            "searchAttributeView",
            json!({"keyword":"本月","includeViewMatches":true})
        )["results"][0]["children"][0]["matched"],
        true
    );
    writer
        .save_table(
            file.id,
            1,
            vec![CellEdit {
                column: TEXT.into(),
                row: FIRST.into(),
                text: "张".into(),
            }],
        )
        .unwrap();
    assert_eq!(status()[FIRST], "filtered");
    assert!(target().is_null());
    assert_eq!(
        read(&db, "getAttributeView", json!({"id":AV}))["av"]["keyValues"][1]["values"][0]["text"]
            ["content"],
        "张"
    );
    assert_eq!(writer.table(file.id).unwrap().revision, 2);
    let out = temp.path().join("original");
    writer.export_snapshot(book, &out).unwrap();
    assert_eq!(
        fs::read(out.join(&file.path)).unwrap(),
        fs::read(dir.join(file.path)).unwrap()
    );
}

#[test]
fn no_access_through_closed_or_trashed_carrier_or_bound_row() {
    for folder in [BOOK, OTHER] {
        let temp = tempdir().unwrap();
        let dir = temp.path().join("data");
        seed(&dir, &av());
        let path = temp.path().join("db");
        let mut writer = Store::open(&path).unwrap();
        writer.import_workspace(&dir).unwrap();
        let db = Store::read_only(&path).unwrap();
        let catalog = writer.book_catalog().unwrap();
        let book = catalog
            .books
            .iter()
            .find(|b| b.folder.as_deref() == Some(folder))
            .unwrap()
            .id;
        let note = writer.list(Some(book), false, "", 0).unwrap()[0].id;
        let visible = || {
            read(&db, "searchAttributeView", json!({"keyword":"书"}))["results"]
                .as_array()
                .unwrap()
                .len()
        };
        let hidden = || {
            assert_eq!(visible(), 0);
            for (op, body) in [
                ("getAttributeView", json!({"id":AV})),
                ("renderAttributeView", json!({"id":AV})),
                ("getAttributeViewKeys", json!({"id":BOUND})),
                ("getAttributeViewPrimaryKeyValues", json!({"id":AV})),
                ("getAttributeViewKeysByAvID", json!({"avID":AV})),
            ] {
                let res = request(&db, op, body);
                assert!(
                    !res.to_string().contains("三体") && !res.to_string().contains("题名"),
                    "{res}"
                );
            }
        };
        assert_eq!(visible(), 1);
        writer.trash(note, 1, true).unwrap();
        hidden();
        writer
            .trash(note, writer.get(note).unwrap().revision, false)
            .unwrap();
        assert_eq!(visible(), 1);
        writer
            .change_book(book, &writer.book_catalog().unwrap().stamp, Change::Close)
            .unwrap();
        hidden();
    }
}

#[test]
fn ambiguous_or_malformed_databases_do_not_return_partial_content() {
    let mut malformed = vec![];
    let mut cached = av();
    cached["keyValues"][1]["values"][0]["relation"] =
        json!({"contents":[{"type":"text","text":{"content":"旧缓存"}}]});
    malformed.push(cached);
    for (field, value) in [
        ("spec", json!(18)),
        ("id", json!(DOC)),
        ("KEYVALUES", json!([])),
    ] {
        let mut doc = av();
        doc[field] = value;
        malformed.push(doc)
    }
    for path in ["/views", "/keyValues", "/keyValues/0/values"] {
        let mut doc = av();
        let list = doc.pointer_mut(path).unwrap().as_array_mut().unwrap();
        list.push(list[0].clone());
        malformed.push(doc);
    }
    for doc in malformed {
        let db = fixture(&doc);
        let response = request(&db, "getAttributeView", json!({"id":AV}));
        assert_ne!(response["code"], 0, "{response}");
        assert!(response["data"].is_null());
    }
    let mut db = fixture(&av());
    let second = tempdir().unwrap();
    seed(second.path(), &av());
    // The workspace importer already rejects duplicate document IDs.
    // Use different documents and carriers sharing only the AV identity.
    for (book, id) in [(BOOK, DOC), (OTHER, BOUND)] {
        let old = second.path().join(book);
        let new = second.path().join(book.replace("2026", "2025"));
        fs::rename(old, &new).unwrap();
        let old_doc = new.join(format!("{id}.sy"));
        let content = fs::read_to_string(&old_doc)
            .unwrap()
            .replace("2026", "2025");
        let new_doc = new.join(format!("{}.sy", id.replace("2026", "2025")));
        fs::rename(old_doc, &new_doc).unwrap();
        fs::write(new_doc, content).unwrap();
    }
    fs::write(
        second.path().join(format!("storage/av/{AV}.json")),
        av().to_string().replace("2026", "2025"),
    )
    .unwrap();
    db.import_workspace(second.path()).unwrap();
    for (op, q) in [
        ("getAttributeView", json!({"id":AV})),
        ("searchAttributeView", json!({"keyword":"书单"})),
        (
            "getAttributeViewSearchTarget",
            json!({"id":CARRIER,"keywords":["三体"]}),
        ),
    ] {
        let response = request(&db, op, q);
        assert_ne!(response["code"], 0, "{response}");
    }
}

#[test]
fn invalid_scope_and_unsupported_execution_are_refused() {
    let db = fixture(&av());
    for (op, q) in [
        ("getAttributeView", json!({"id":AV,"blockID":BOUND})),
        (
            "getAttributeViewKeys",
            json!({"id":BOUND,"automaticRefresh":true}),
        ),
        (
            "getAttributeView",
            json!({"id":AV,"relationDependencyContext":{}}),
        ),
        (
            "getAttributeViewPrimaryKeyValues",
            json!({"id":AV,"pageSize":501}),
        ),
        (
            "getAttributeViewKeysByID",
            json!({"avID":AV,"keyIDs":[false]}),
        ),
        ("getAttributeViewFieldViews", json!({"avID":AV,"keyID":DOC})),
        ("setAttributeViewName", json!({"id":AV,"name":"不可写"})),
    ] {
        assert_ne!(request(&db, op, q)["code"], 0, "{op}");
    }
    assert_eq!(
        read(&db, "getAttributeView", json!({"id":"../../secret"})),
        json!({"av":null})
    );
}

#[test]
fn same_names_stay_distinct_and_an_orphan_file_is_not_a_carrier() {
    let temp = tempdir().unwrap();
    let data = temp.path();
    seed(data, &av());
    let id = "20240208155918-uylgwba";
    let mirror = "20261027000000-avtab02";
    let orphan = "20240208155918-uylgwbc";
    let path = data.join(BOOK).join(format!("{DOC}.sy"));
    let mut doc: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    doc["Children"].as_array_mut().unwrap().push(
        json!({"Type":"NodeAttributeView","ID":mirror,"AttributeViewID":id,
        "Properties":{"id":mirror},"AttributeViewType":"table"}),
    );
    fs::write(path, doc.to_string()).unwrap();
    for key in [id, orphan] {
        let empty = json!({"spec":17,"id":key,"name":"书单","keyValues":[
            {"key":{"type":"block","id":"20240208155918-gex3vhd","name":"空列"},"values":[]}],
            "views":[{"id":"20240208155918-7wjzu7q","name":"空表","type":"table","itemIds":[]}]});
        fs::write(
            data.join(format!("storage/av/{key}.json")),
            empty.to_string(),
        )
        .unwrap();
    }
    let mut db = Store::open(":memory:").unwrap();
    db.import_workspace(data).unwrap();
    let find = |excluded: Value| {
        read(
            &db,
            "searchAttributeView",
            json!({"keyword":"书单","excludes":excluded}),
        )
    };
    let result = find(json!([]));
    assert_eq!(result["results"].as_array().unwrap().len(), 2);
    assert_eq!(find(json!([AV]))["results"][0]["blockID"], mirror);
    assert_eq!(find(json!([id]))["results"][0]["blockID"], CARRIER);
    assert_eq!(
        read(&db, "getAttributeView", json!({"id":orphan})),
        json!({"av":null})
    );
    assert_eq!(
        read(&db, "getAttributeViewPrimaryKeyValues", json!({"id":id}))["total"],
        0
    );
    assert_ne!(
        request(
            &db,
            "getAttributeViewPrimaryKeyValues",
            json!({"id":id,"blockID":CARRIER})
        )["code"],
        0
    );
}

#[test]
#[ignore = "requires the original SiYuan guide"]
fn all_guide_database_files_resolve_via_active_carriers() {
    let root = Path::new("../siyuanVIP/app/guide");
    let mut db = Store::open(":memory:").unwrap();
    let report = db.import_workspace(&root.canonicalize().unwrap()).unwrap();
    let mut ids = std::collections::BTreeSet::new();
    for book in report.books {
        for file in db.resources(book).unwrap() {
            if file.path.contains("/storage/av/") && file.path.ends_with(".json") {
                ids.insert(
                    Path::new(&file.path)
                        .file_stem()
                        .unwrap()
                        .to_str()
                        .unwrap()
                        .to_owned(),
                );
            }
        }
    }
    assert_eq!(ids.len(), 20);
    for id in ids {
        let data = read(&db, "getAttributeView", json!({"id":id}));
        assert_eq!(data["av"]["id"], id);
        assert!(!data["av"]["views"].as_array().unwrap().is_empty());
        for view in data["av"]["views"].as_array().unwrap() {
            let instance = read(
                &db,
                "renderAttributeView",
                json!({"id":id,"viewID":view["id"]}),
            );
            assert_eq!(instance["view"]["id"], view["id"]);
        }
    }
}

#[test]
fn protyle_render_projects_visible_rows_and_never_creates_or_mutates_files() {
    let mut doc = av();
    let gallery = "20240208155918-j5lys79";
    doc["views"].as_array_mut().unwrap().push(json!({
        "type":"gallery","id":gallery,"name":"图册","itemIds":[SECOND,FIRST],
        "gallery":{"showIcon":true,"fields":[{"id":TEXT,"fullRow":true},{"id":KEY}]}
    }));
    let db = fixture(&doc);
    let original = read(&db, "getAttributeView", json!({"id":AV}));
    let render = |q| read(&db, "renderAttributeView", q);
    let data = render(
        json!({"id":AV,"blockID":CARRIER,"viewID":"","page":1,"pageSize":0,
        "groupPaging":{},"initialLayout":"table","createIfNotExist":true,"query":"",
        "automaticRefresh":false,"preserveHTTPResults":false,"targetItemID":SECOND,
        "targetGroupID":"","deferHTTPTemplates":true}),
    );
    assert_eq!(data["viewType"], "table");
    assert_eq!(data["views"][1]["id"], gallery);
    assert_eq!(data["target"]["status"], "filtered");
    assert_eq!(data["view"]["rowCount"], 1);
    assert_eq!(data["view"]["columns"][1]["hidden"], true);
    assert_eq!(
        data["view"]["rows"][0]["cells"][1]["value"]["text"]["content"],
        "刘慈欣"
    );
    assert!(!data.to_string().contains("private"));
    let page = render(json!({"id":AV,"viewID":gallery,"pageSize":1}));
    let card = &page["view"]["cards"][0];
    assert_eq!(page["view"]["cardCount"], 2);
    assert_eq!(page["view"]["cards"].as_array().unwrap().len(), 1);
    assert_eq!(page["view"]["fields"][0]["fullRow"], true);
    assert_eq!(card["id"], SECOND);
    assert_eq!(card["values"][0]["value"]["text"]["content"], "");
    assert_eq!(card["values"][0]["id"], card["values"][0]["value"]["id"]);
    assert_eq!(card["values"][1]["value"]["block"]["id"], BOUND);
    let target = render(json!({"id":AV,"viewID":gallery,"pageSize":1,"targetItemID":FIRST}));
    assert_eq!(target["target"]["index"], 1);
    assert_eq!(target["view"]["cards"].as_array().unwrap().len(), 2);
    let search = render(json!({"id":AV,"viewID":gallery,"query":"刘"}));
    assert_eq!(search["view"]["cardCount"], 1);
    assert_eq!(search["view"]["cards"][0]["id"], FIRST);
    assert_eq!(
        render(json!({"id":AV,"ignoreRows":true}))["view"]["rows"],
        json!([])
    );
    let missing = request(&db, "renderAttributeView", json!({"id":AV,"viewID":DOC}));
    assert_eq!(missing["data"], json!({"error":"viewNotFound"}));
    for q in [
        json!({"id":AV,"blockID":BOUND}),
        json!({"id":DOC,"createIfNotExist":true}),
        json!({"id":AV,"pageSize":"100"}),
        json!({"id":AV,"query":5}),
        json!({"id":AV,"query":"x".repeat(4097)}),
        json!({"id":AV,"relationContext":{}}),
    ] {
        assert_ne!(request(&db, "renderAttributeView", q)["code"], 0);
    }
    assert_eq!(read(&db, "getAttributeView", json!({"id":AV})), original);
    assert_eq!(
        read(&db, "getAttributeView", json!({"id":DOC})),
        json!({"av":null})
    );
}

#[test]
fn render_rejects_duplicate_column_placement_and_unauthorized_relation_targets() {
    let mut doc = av();
    doc["views"][0]["table"]["columns"][1]["id"] = json!(KEY);
    let response = |doc: &Value| request(&fixture(doc), "renderAttributeView", json!({"id":AV}));
    assert_ne!(response(&doc)["code"], 0);
    let mut doc = av();
    doc["keyValues"][1] =
        json!({"key":{"type":"relation","id":TEXT,"name":"Link","relation":{"avID":DOC}}});
    doc["views"][0]["filters"] = json!([]);
    assert_ne!(response(&doc)["code"], 0);
}
