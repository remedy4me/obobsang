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

fn batch(ops: Value) -> Value {
    json!({"reqId":1234,"session":"protyle","app":"desktop","transactions":[{"doOperations":ops}]})
}

fn editable_av() -> Value {
    let mut doc = av();
    doc["views"][0]["filters"] = json!([]);
    doc
}

fn change_author(s: &str) -> Value {
    json!({"action":"updateAttrViewCell","avID":AV,"blockID":CARRIER,"keyID":TEXT,"rowID":FIRST,
        "id":"20240208155932-xyjs1nc","data":{"type":"text","text":{"content":s}}})
}

#[test]
fn renderer_av_atomic_batch_has_the_go_receipt_and_rejects_stale_or_cross_scope_changes() {
    let db = fixture(&editable_av());
    let read_view = || {
        db.renderer_av_render(&json!({"id":AV,"blockID":CARRIER}))
            .unwrap()
    };
    let (_, rev) = read_view();
    let payload = json!({"reqId":1234,"transactions":[{"doOperations":[change_author("A"),
        {"action":"doUpdateUpdated","id":CARRIER,"data":"20261212123456"}],
        "undoOperations":[change_author("刘慈欣")]}]});
    let (ack, next) = db.renderer_av_transactions_for(AV, &payload, rev).unwrap();
    assert_eq!(ack["code"], 0);
    assert_eq!(ack["data"][0]["timestamp"], 1234);
    assert_eq!(ack["data"][0]["doOperations"][0]["rootID"], "");
    assert_eq!(
        ack["data"][0]["undoOperations"][0]["data"]["text"]["content"],
        "刘慈欣"
    );
    assert_eq!(next, rev + 1);
    assert!(db.renderer_av_transactions_for(AV, &payload, rev).is_err());
    assert!(
        db.renderer_av_transactions_for(DOC, &payload, next)
            .is_err()
    );
    let before = read(&db, "getAttributeView", json!({"id":AV}));
    assert_eq!(
        before["av"]["keyValues"][1]["values"][0]["text"]["content"],
        "A"
    );
    for invalid in [
        json!({"action":"setAttrViewName","id":DOC,"data":"wrong"}),
        json!({"action":"update","id":CARRIER,"data":"text"}),
        json!({"action":"doUpdateUpdated","id":BOUND,"data":"20261212123456"}),
        json!({"action":"setAttrViewColHidden","blockID":BOUND,"avID":AV,"id":TEXT,"data":false}),
        json!({"action":"setAttrViewColHidden","viewID":DOC,"avID":AV,"id":TEXT,"data":false}),
        json!({"action":"removeAttrViewCol","avID":AV,"id":KEY}),
        json!({"action":"removeAttrViewBlock","avID":AV,"srcIDs":[SECOND]}),
        json!({"action":"updateAttrViewCell","avID":AV,"rowID":SECOND,"keyID":KEY,"data":{"type":"block","block":{"content":"bad"}}}),
        json!({"action":"updateAttrViewCell","avID":AV,"rowID":FIRST,"keyID":TEXT,"id":DOC,"data":{"type":"text","text":{"content":"bad"}}}),
        json!({"action":"updateAttrViewCell","avID":AV,"rowID":FIRST,"keyID":TEXT,"data":{"type":"text","text":{"content":"bad","rich":[]}}}),
    ] {
        let tx = batch(json!([change_author("must roll back"), invalid]));
        assert!(
            db.renderer_av_transactions_for(AV, &tx, next).is_err(),
            "{invalid}"
        );
        assert_eq!(read_view().1, next);
        assert_eq!(read(&db, "getAttributeView", json!({"id":AV})), before);
    }
}

#[test]
fn renderer_av_roundtrip_changes_in_current_export_only() {
    let temp = tempdir().unwrap();
    let data = temp.path().join("data");
    let source = editable_av();
    seed(&data, &source);
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(&data).unwrap().books[0];
    let row = "20261212123456-newrow1";
    let col = "20261212123456-column1";
    let read_view = || {
        db.renderer_av_render(&json!({"id":AV,"blockID":CARRIER}))
            .unwrap()
    };
    let (_, rev) = read_view();
    let ops = json!([
        {"action":"addAttrViewCol","avID":AV,"id":col,"name":"进度","type":"number","previousID":KEY},
        {"action":"insertAttrViewBlock","avID":AV,"blockID":CARRIER,"viewID":VIEW,"previousID":FIRST,
            "srcs":[{"id":"20261212123456-source1","itemID":row,"isDetached":true,"content":""}]},
        {"action":"updateAttrViewCells","avID":AV,"cellUpdates":[
            {"rowID":row,"keyID":KEY,"data":{"type":"block","block":{"content":"计划"}}},
            {"rowID":row,"keyID":col,"data":{"type":"number","number":{"content":123.5,"isNotEmpty":true}}}]},
        {"action":"setAttrViewColsWidth","avID":AV,"data":{(col):"219px"}},
        {"action":"setAttrViewColHidden","avID":AV,"id":TEXT,"data":false},
        {"action":"sortAttrViewRow","avID":AV,"id":row,"viewID":VIEW,"previousID":SECOND},
        {"action":"setAttrViewName","id":AV,"data":"记录册"}]);
    let (receipt, next) = db
        .renderer_av_transactions_for(AV, &batch(ops), rev)
        .unwrap();
    assert_eq!(
        receipt["data"][0]["doOperations"][1]["retData"]["insertedItemIDs"],
        json!([row])
    );
    let (rendered, version) = read_view();
    assert_eq!(version, next);
    let view = &rendered["data"]["view"];
    assert_eq!(view["rows"][2]["id"], row);
    assert_eq!(
        view["rows"][2]["cells"][1]["value"]["number"]["content"],
        123.5
    );
    assert_eq!(view["columns"][1]["width"], "219px");
    assert_eq!(view["columns"][2]["hidden"], false);
    let current = temp.path().join("current");
    db.export_current(book, &current).unwrap();
    let path = format!("storage/av/{AV}.json");
    let read_json = |file| serde_json::from_slice::<Value>(&fs::read(file).unwrap()).unwrap();
    let updated = read_json(current.join(&path));
    assert_eq!(updated["name"], "记录册");
    assert_eq!(updated["extension"], "private");
    assert_eq!(updated["keyValues"][0]["key"]["extra"], "private");
    assert_eq!(read_json(data.join(&path)), source);
    let snapshot = temp.path().join("snapshot");
    db.export_snapshot(book, &snapshot).unwrap();
    assert_eq!(read_json(snapshot.join(&path)), source);
    let remove = batch(
        json!([{"action":"removeAttrViewBlock","avID":AV,"srcIDs":[row]},
        {"action":"removeAttrViewCol","avID":AV,"id":col}]),
    );
    let (_, rev) = db.renderer_av_transactions_for(AV, &remove, next).unwrap();
    let (after, version) = read_view();
    assert_eq!(version, rev);
    assert_eq!(after["data"]["view"]["rowCount"], 2);
    assert_eq!(
        after["data"]["view"]["columns"].as_array().unwrap().len(),
        2
    );
}

#[test]
fn renderer_av_switch_is_per_carrier_and_batch_scope_binds_following_layout_edits() {
    let mut doc = editable_av();
    let other = "20261212123456-second1";
    let mut second = doc["views"][0].clone();
    second["id"] = other.into();
    second["table"]["id"] = "20261212123456-second2".into();
    doc["views"].as_array_mut().unwrap().push(second);
    let db = fixture(&doc);
    let (_, rev) = db.renderer_av_render(&json!({"id":AV})).unwrap();
    let switch = json!({"action":"setAttrViewBlockView","avID":AV,"id":other,"blockID":CARRIER});
    let change =
        json!({"action":"setAttrViewColHidden","avID":AV,"blockID":CARRIER,"id":TEXT,"data":false});
    let (_, next) = db
        .renderer_av_transactions_for(AV, &batch(json!([switch])), rev)
        .unwrap();
    assert_eq!(next, rev);
    let (_, next) = db
        .renderer_av_transactions_for(AV, &batch(json!([switch, change])), next)
        .unwrap();
    let current = read(&db, "getAttributeView", json!({"id":AV}));
    let views = &current["av"]["views"];
    assert_eq!(views[0]["table"]["columns"][1]["hidden"], true);
    assert_eq!(views[1]["table"]["columns"][1]["hidden"], false);
    for (block, view) in [(BOUND, other), (CARRIER, DOC)] {
        let op = json!({"action":"setAttrViewBlockView","avID":AV,"id":view,"blockID":block});
        assert!(
            db.renderer_av_transactions_for(AV, &batch(json!([op])), next)
                .is_err()
        );
    }
}

#[test]
fn protyle_text_source_round_trips_and_rejects_unverified_replacements() {
    let db = fixture(&editable_av());
    let request = json!({"id":AV,"blockID":CARRIER});
    let (_, rev) = db.renderer_av_render(&request).unwrap();
    let source = |name: &str| json!({"format":"kramdown","spec":1,"content":format!("{name}\n{{: id=\"20261212112113-7aix7qw\"}}\n\n{{: id=\"20261212112114-hju18zi\"}}")});
    let mut op = change_author("liu");
    op["data"]["id"] = op["id"].clone();
    op["data"]["keyID"] = TEXT.into();
    op["data"]["blockID"] = FIRST.into();
    op["data"]["text"]["rich"] = source("liu");
    let mut input =
        batch(json!([op,{"action":"doUpdateUpdated","id":CARRIER,"data":"20261212112116"}]));
    input["transactions"][0]["undoOperations"] = json!([change_author("刘慈欣")]);
    let (_, next) = db.renderer_av_transactions_for(AV, &input, rev).unwrap();
    let rendered = || {
        db.renderer_av_render(&request).unwrap().0["data"]["view"]["rows"][0]["cells"][1]["value"]["text"].clone()
    };
    assert_eq!(rendered(), op["data"]["text"]);
    for bad in [
        source("wrong"),
        source("<script>x</script>"),
        json!({"spec":2,"format":"kramdown","content":"x"}),
        json!({"spec":1,"format":"kramdown","content":"liu"}),
    ] {
        let mut malformed = op.clone();
        malformed["data"]["text"]["rich"] = bad;
        assert!(
            db.renderer_av_transactions_for(
                AV,
                &batch(json!([change_author("rollback"), malformed])),
                next
            )
            .is_err()
        );
        assert_eq!(rendered(), op["data"]["text"]);
    }
    let mut edited = change_author("Liu 刘");
    edited["data"]["text"]["rich"] = source("Liu 刘");
    let (_, next) = db
        .renderer_av_transactions_for(AV, &batch(json!([edited])), next)
        .unwrap();
    assert_eq!(rendered(), edited["data"]["text"]);
    db.renderer_av_transactions_for(AV, &batch(json!([change_author("刘慈欣")])), next)
        .unwrap();
    assert_eq!(rendered(), json!({"content":"刘慈欣"}));
}

#[test]
fn only_the_opened_editor_can_edit_its_rendered_view() {
    use obobsang::api::renderer::Editors;
    let db = fixture(&editable_av());
    let mut editors = Editors::default();
    let render = json!({"id":AV,"blockID":CARRIER,"obobsangSession":"protyle"});
    let edit = batch(json!([change_author("林")]));
    assert_eq!(editors.render_view(&db, &render).unwrap()["code"], 0);
    assert!(editors.apply(&db, &edit).is_err());
    editors
        .open(&db, &json!({"id":DOC,"obobsangSession":"protyle"}))
        .unwrap();
    assert!(editors.apply(&db, &edit).is_err());
    editors.render_view(&db, &render).unwrap();
    editors
        .open(&db, &json!({"id":DOC,"obobsangSession":"other"}))
        .unwrap();
    let mut stale = render.clone();
    stale["obobsangSession"] = "other".into();
    editors.render_view(&db, &stale).unwrap();
    assert_eq!(editors.apply(&db, &edit).unwrap()["code"], 0);
    let mut old = batch(json!([change_author("旧值")]));
    old["session"] = "other".into();
    assert!(editors.apply(&db, &old).is_err());
    assert!(editors.render_view(&db, &stale).is_err());
    let latest = editors.render_view(&db, &render).unwrap();
    assert!(latest.to_string().contains("林"));
    editors.close("protyle");
    assert!(editors.apply(&db, &edit).is_err());
}

#[test]
fn protyle_displays_membership_next_to_a_carrier_without_granting_a_binding() {
    let tmp = tempdir().unwrap();
    seed(tmp.path(), &editable_av());
    let path = tmp.path().join(BOOK).join(format!("{DOC}.sy"));
    let paragraph = "20261027110101-para001";
    let mut root: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    root["Children"].as_array_mut().unwrap().insert(
        0,
        json!({
            "ID":paragraph,"Type":"NodeParagraph",
            "Properties":{"id":paragraph,"custom-avs":AV},
            "Children":[{"Type":"NodeText","Data":"起始 First paragraph"}]
        }),
    );
    fs::write(path, root.to_string()).unwrap();
    let mut db = Store::open(":memory:").unwrap();
    db.import_workspace(tmp.path()).unwrap();
    let mut editors = obobsang::api::renderer::Editors::default();
    let page = editors
        .open(&db, &json!({"id":DOC,"obobsangSession":"protyle"}))
        .unwrap();
    let dom = page["content"].as_str().unwrap();
    assert!(dom.contains(&format!("custom-avs=\"{AV}\"")));
    assert!(dom.contains("protyle-attr--av") && dom.contains("#iconDatabase"));
    assert!(dom.contains("data-type=\"NodeAttributeView\""));
    let wrong = json!({"id":AV,"blockID":paragraph,"obobsangSession":"protyle"});
    assert!(editors.render_view(&db, &wrong).is_err());
    assert!(
        editors
            .apply(&db, &batch(json!([change_author("另一位")])))
            .is_err()
    );
}

#[test]
fn protyle_new_row_previews_defaults_without_writing() {
    let mut doc = editable_av();
    let db = fixture(&doc);
    let op = "getAttributeViewAddingBlockDefaultValues";
    let req = json!({"avID":AV,"blockID":CARRIER,"previousID":SECOND,"groupID":""});
    assert_eq!(read(&db, op, req.clone()), json!({"values":null}));
    for prop in ["blockID", "viewID", "groupID"] {
        let mut bad = req.clone();
        bad[prop] = DOC.into();
        assert_ne!(request(&db, op, bad)["code"], 0);
    }
    doc["views"][0]["filters"] = json!([{"combination":"and","filters":[{"column":TEXT,"operator":"=","value":{"type":"text","text":{"content":"new"}}}]}]);
    let db = fixture(&doc);
    let version = || {
        db.renderer_av_render(&json!({"id":AV,"blockID":CARRIER}))
            .unwrap()
            .1
    };
    let old = version();
    let preview = read(&db, op, req);
    assert_eq!(preview["values"][TEXT]["text"]["content"], "new");
    assert_eq!(preview["values"][TEXT]["keyID"], TEXT);
    assert!(preview["values"][TEXT].get("blockID").is_none());
    assert_eq!(version(), old);
}

const INSERTED_AUTHOR_ROW: &str = "20261212123456-newrow1";

fn author_filter() -> Value {
    let mut doc = editable_av();
    doc["views"][0]["filters"] = json!([{"combination":"and","filters":[
        {"column":TEXT,"operator":"Is not empty","value":{"type":"text","text":{"content":""}}}
    ]}]);
    doc["keyValues"][1]["values"][0]["text"]["content"] = "Alice".into();
    doc["keyValues"][1]["values"].as_array_mut().unwrap().push(json!({
        "id":"20240208155932-xyjs1nd","keyID":TEXT,"type":"text","blockID":SECOND,"text":{"content":"Bob"}
    }));
    doc
}

fn author_insertion(
    db: &Store,
    previous: &str,
    group: &str,
    expected: Option<&str>,
) -> (Value, i64) {
    let row = INSERTED_AUTHOR_ROW;
    let version = || {
        db.renderer_av_render(&json!({"id":AV,"blockID":CARRIER}))
            .unwrap()
            .1
    };
    let before = version();
    let preview = read(
        db,
        "getAttributeViewAddingBlockDefaultValues",
        json!({"avID":AV,"blockID":CARRIER,"viewID":VIEW,"groupID":group,"previousID":previous,"addingBlockID":row}),
    );
    assert_eq!(
        preview["values"][TEXT]["text"]["content"].as_str(),
        expected,
        "preview after {previous}"
    );
    assert_eq!(version(), before);
    let insert = batch(json!([{
        "action":"insertAttrViewBlock","avID":AV,"blockID":CARRIER,"viewID":VIEW,"groupID":group,"previousID":previous,
        "srcs":[{"id":"20261212123456-source1","itemID":row,"isDetached":true,"content":""}]
    }]));
    (insert, before)
}

fn check_new_author(db: &Store, previous: &str, group: &str, expected: Option<&str>) {
    let (insert, before) = author_insertion(db, previous, group, expected);
    let row = INSERTED_AUTHOR_ROW;
    let (_, next) = db
        .renderer_av_transactions_for(AV, &insert, before)
        .unwrap();
    assert_eq!(next, before + 1);
    let stored = read(db, "getAttributeView", json!({"id":AV}));
    let authors = stored["av"]["keyValues"][1]["values"].as_array().unwrap();
    assert_eq!(
        authors
            .iter()
            .find(|v| v["blockID"] == row)
            .and_then(|v| v["text"]["content"].as_str()),
        expected
    );
    let statuses = read(
        db,
        "getAttributeViewItemStatuses",
        json!({"id":AV,"blockID":CARRIER,"viewID":VIEW,"itemIDs":[row]}),
    );
    assert_eq!(
        statuses[row],
        if expected.is_some() {
            "visible"
        } else {
            "filtered"
        }
    );
}

#[test]
fn filtered_insertion_samples_the_visible_anchor_or_first_rendered_row() {
    let mut doc = author_filter();
    check_new_author(&fixture(&doc), FIRST, "", Some("Alice"));
    check_new_author(&fixture(&doc), SECOND, "", Some("Bob"));
    check_new_author(&fixture(&doc), "", "", Some("Alice"));
    doc["views"][0]["sorts"] = json!([{"column":TEXT,"order":"DESC"}]);
    check_new_author(&fixture(&doc), "", "", Some("Bob"));
    check_new_author(&fixture(&doc), FIRST, "", Some("Alice"));
    doc["views"][0]["itemIds"] = json!([]);
    check_new_author(&fixture(&doc), "", "", Some("Bob"));
}

#[test]
fn filtered_insertion_never_substitutes_another_row_for_a_missing_anchor() {
    let mut doc = author_filter();
    let db = fixture(&doc);
    let (insert, before) = author_insertion(&db, DOC, "", None);
    assert!(
        db.renderer_av_transactions_for(AV, &insert, before)
            .is_err()
    );
    assert_eq!(
        db.renderer_av_render(&json!({"id":AV,"blockID":CARRIER}))
            .unwrap()
            .1,
        before
    );
    // Bob still has a text value but no longer passes the independent title filter.
    doc["views"][0]["filters"][0]["filters"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "column":KEY,"operator":"=","value":{"type":"block","block":{"content":"三体"}}
        }));
    check_new_author(&fixture(&doc), SECOND, "", None);
}

#[test]
fn drag_receipts_check_full_order_sort_conflicts_and_undo() {
    let mut doc = editable_av();
    doc["views"][0]["sorts"] = json!([{"column":TEXT,"order":"ASC"}]);
    doc["views"][0]["pageSize"] = 1.into();
    let db = fixture(&doc);
    let read_view = || {
        db.renderer_av_render(&json!({"id":AV,"blockID":CARRIER}))
            .unwrap()
    };
    let preview = read(
        &db,
        "getAttributeViewRowSort",
        json!({"avID":AV,"blockID":CARRIER,"viewID":VIEW,"groupID":"","itemIDs":[SECOND],"previousID":"","nextID":FIRST}),
    );
    assert_eq!(preview["conflict"], true);
    let op = &preview["doOperations"][0];
    assert_eq!(
        op["data"]["rowOrder"],
        json!({"sorts":[],"itemIDs":[SECOND,FIRST],"groups":{}})
    );
    assert_eq!(op["data"]["expected"]["sorts"], doc["views"][0]["sorts"]);
    let before = read_view();
    for key in ["expected", "rowOrder"] {
        let mut invalid = op.clone();
        invalid["data"][key]["itemIDs"] = json!([FIRST, FIRST]);
        assert!(
            db.renderer_av_transactions_for(AV, &batch(json!([invalid])), before.1)
                .is_err()
        );
        assert_eq!(read_view().1, before.1);
    }
    let (_, next) = db
        .renderer_av_transactions_for(AV, &batch(preview["doOperations"].clone()), before.1)
        .unwrap();
    assert_eq!(read_view().0["data"]["view"]["rows"][0]["id"], SECOND);
    assert!(
        db.renderer_av_transactions_for(AV, &batch(preview["doOperations"].clone()), next)
            .is_err()
    );
    db.renderer_av_transactions_for(AV, &batch(preview["undoOperations"].clone()), next)
        .unwrap();
    assert_eq!(
        read_view().0["data"]["view"]["sorts"],
        doc["views"][0]["sorts"]
    );
}

fn with_status(mut doc: Value, status: &str) -> Value {
    doc["keyIDs"].as_array_mut().unwrap().push(status.into());
    doc["keyValues"].as_array_mut().unwrap().push(json!({
        "key":{"id":status,"name":"Status","type":"mSelect","options":[{"name":"Red","color":"5"},{"name":"Green","color":"2"},{"name":"Blue","color":"4"}]},
        "values":[{"id":"20261025000001-value00","keyID":status,"type":"mSelect","blockID":FIRST,"mSelect":[{"content":"Red","color":"5"},{"content":"Green","color":"2"}]}]
    }));
    doc["views"][0]["table"]["columns"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id":status}));
    doc
}

#[test]
fn filtered_insertion_never_samples_a_different_group() {
    let status = "20261025000000-status1";
    let doc = with_status(author_filter(), status);
    for (name, expected) in [("Red", Some("Alice")), ("Blue", None)] {
        let db = fixture(&doc);
        let snap = || {
            db.renderer_av_render(&json!({"id":AV,"blockID":CARRIER}))
                .unwrap()
        };
        let group = json!({"action":"setAttrViewGroup","avID":AV,"blockID":CARRIER,
            "data":{"field":status,"method":0,"range":null,"order":0,"hideEmpty":false}});
        db.renderer_av_transactions_for(AV, &batch(json!([group])), snap().1)
            .unwrap();
        let rendered = snap().0;
        let id = rendered["data"]["view"]["groups"]
            .as_array()
            .unwrap()
            .iter()
            .find(|g| g["name"] == name)
            .unwrap()["id"]
            .as_str()
            .unwrap();
        check_new_author(&db, "", id, expected);
    }
}

#[test]
fn grouped_rows_refresh_membership_and_preserve_other_choices() {
    let status = "20261025000000-status1";
    let doc = with_status(editable_av(), status);
    let db = fixture(&doc);
    let snap = || {
        db.renderer_av_render(&json!({"id":AV,"blockID":CARRIER}))
            .unwrap()
    };
    let apply = |op: Value| db.renderer_av_transactions_for(AV, &batch(json!([op])), snap().1);
    let mut group = json!({"action":"setAttrViewGroup","avID":AV,"blockID":CARRIER,
        "data":{"field":status,"method":0,"range":null,"order":0,"hideEmpty":false}});
    apply(group.clone()).unwrap();
    let grouped = snap();
    let view = &grouped.0["data"]["view"];
    assert_eq!(view["group"]["order"], 3);
    let groups = &view["groups"];
    let id = |name: &str| {
        groups
            .as_array()
            .unwrap()
            .iter()
            .find(|g| g["name"] == name)
            .unwrap()["id"]
            .clone()
    };
    let (red, blue) = (id("Red"), id("Blue"));
    let drag = json!({"action":"sortAttrViewRow","avID":AV,"blockID":CARRIER,"viewID":VIEW,"id":FIRST,"groupID":red,"targetGroupID":blue,"previousID":""});
    let mut bad = drag.clone();
    bad["targetGroupID"] = DOC.into();
    assert!(apply(bad).is_err());
    assert_eq!(snap().1, grouped.1);
    apply(drag.clone()).unwrap();
    assert!(apply(drag).is_err());
    let result = read(&db, "getAttributeView", json!({"id":AV}));
    let values = &result["av"]["keyValues"][2]["values"];
    assert_eq!(values[0]["id"], "20261025000001-value00");
    assert_eq!(values[0]["mSelect"][0]["content"], "Green");
    assert_eq!(values[0]["mSelect"][1]["content"], "Blue");
    let previous = snap().1;
    for attr in [
        json!({"method":2,"field":status}),
        json!({"field":status,"valueSource":"rendered"}),
        json!({"field":status,"order":5}),
    ] {
        group["data"] = attr;
        assert!(apply(group.clone()).is_err());
        assert_eq!(snap().1, previous);
    }
}

#[test]
fn presentation_settings_are_view_scoped_and_rejected_atomically() {
    let mut doc = editable_av();
    let gallery = "20261025120000-gallery";
    doc["views"].as_array_mut().unwrap().push(json!({"id":gallery,"type":"gallery","name":"Shelf","itemIds":[FIRST,SECOND],"gallery":{"id":gallery,"fields":[{"id":KEY},{"id":TEXT}],"showIcon":true,"cardWidth":210}}));
    let db = fixture(&doc);
    let render = |view: &str| {
        db.renderer_av_render(&json!({"id":AV,"blockID":CARRIER,"viewID":view}))
            .unwrap()
    };
    let rev = render(gallery).1;
    let setting = |action: &str, value: Value| json!({"action":action,"avID":AV,"blockID":CARRIER,"viewID":gallery,"data":value});
    let width = setting("setAttrViewCardWidth", json!(300));
    for invalid in [
        setting("setAttrViewCardWidth", json!(601)),
        setting("setAttrViewCardAspectRatioValue", json!(-1)),
        setting("setAttrViewWrapField", json!("true")),
        json!({"action":"setAttrViewViewIcon","avID":AV,"id":gallery,"data":"<svg onload=alert(1)>"}),
        json!({"action":"sortAttrViewView","avID":AV,"id":gallery,"previousID":DOC}),
    ] {
        assert!(
            db.renderer_av_transactions_for(AV, &batch(json!([width, invalid])), rev)
                .is_err()
        );
        assert_eq!(render(gallery).1, rev);
    }
    db.renderer_av_transactions_for(
        AV,
        &batch(json!([width,setting("setAttrViewShowIcon",json!(false)),
        {"action":"setAttrViewViewName","avID":AV,"id":gallery,"data":" Renamed "},
        {"action":"sortAttrViewView","avID":AV,"id":gallery,"previousID":""}])),
        rev,
    )
    .unwrap();
    let result = render(gallery).0;
    assert_eq!(result["data"]["view"]["cardWidth"], 300);
    assert_eq!(result["data"]["view"]["showRelationIcon"], true);
    assert_eq!(result["data"]["views"][0]["name"], "Renamed");
    assert_eq!(render(VIEW).0["data"]["view"]["name"], "本月");
}

#[test]
fn detached_primary_two_paragraph_dom_round_trips_and_undo_clears_source() {
    let db = fixture(&editable_av());
    let snap = || {
        db.renderer_av_render(&json!({"id":AV,"blockID":CARRIER}))
            .unwrap()
    };
    let title = |name: &str| {
        let paragraph = |idx: usize, id: &str, content: &str| {
            format!(
                "<div data-node-id=\"{id}\" data-node-index=\"{idx}\" data-type=\"NodeParagraph\" class=\"p\" updated=\"{}\"><div contenteditable=\"true\" spellcheck=\"false\">{content}</div><div class=\"protyle-attr\" contenteditable=\"false\">\u{200b}</div></div>",
                &id[..14]
            )
        };
        let dom = paragraph(1, "20261212113546-l6oum66", name)
            + &paragraph(2, "20261212113547-v6iw1kf", "");
        json!({"action":"updateAttrViewCell","avID":AV,"blockID":CARRIER,"keyID":KEY,"rowID":FIRST,"id":"20240208155932-xyjs1na",
            "data":{"id":"20240208155932-xyjs1na","type":"block","keyID":KEY,"blockID":FIRST,"isDetached":true,"block":{"content":name,"icon":"","rich":null,"richBlockDOM":dom}}})
    };
    let first = title("star");
    let edit = |v: Value| db.renderer_av_transactions_for(AV, &batch(json!([v])), snap().1);
    edit(first.clone()).unwrap();
    let (render, revision) = snap();
    let stored = &render["data"]["view"]["rows"][0]["cells"][0]["value"]["block"];
    assert_eq!(
        stored["richBlockDOM"],
        first["data"]["block"]["richBlockDOM"]
    );
    assert_eq!(
        stored["rich"]["content"],
        "star\n{: id=\"20261212113546-l6oum66\"}\n\n{: id=\"20261212113547-v6iw1kf\"}"
    );
    let mut mismatch = first.clone();
    mismatch["data"]["block"]["content"] = "Another".into();
    let mut invalid = first.clone();
    invalid["data"]["block"]["richBlockDOM"] = "<script>bad()</script>".into();
    let mut bound = first.clone();
    bound["data"]["isDetached"] = false.into();
    let mut foreign = first.clone();
    foreign["data"]["block"]["id"] = CARRIER.into();
    for bad in [
        mismatch,
        invalid,
        bound,
        foreign,
        title("<span>styled</span>"),
        title("**styled**"),
    ] {
        assert!(edit(bad).is_err());
        assert_eq!(snap().1, revision);
    }
    edit(title("再次")).unwrap();
    let mut plain = first;
    plain["data"]["block"] = json!({"content":"三体","icon":""});
    edit(plain).unwrap();
    let latest = snap().0;
    let row = &latest["data"]["view"]["rows"][0]["cells"][0]["value"];
    assert_eq!(row["block"]["content"], "三体");
    assert_eq!(row["id"], "20240208155932-xyjs1na");
    assert!(row["block"].get("rich").is_none());
    assert!(row["block"].get("richBlockDOM").is_none());
}

#[test]
fn option_list_cannot_delete_rename_or_recolor_existing_references() {
    let mut doc = editable_av();
    doc["keyValues"][1] = json!({"key":{"id":TEXT,"name":"Category","type":"select","options":[{"name":"X","color":"2","extension":"preserve"}]},
        "values":[{"id":"20240208155932-xyjs1nc","keyID":TEXT,"blockID":FIRST,"type":"select","mSelect":[{"content":"X","color":"2"}]}]});
    let db = fixture(&doc);
    let op =
        |data: Value| json!({"action":"updateAttrViewColOptions","avID":AV,"id":TEXT,"data":data});
    let rev = || {
        db.renderer_av_render(&json!({"id":AV,"blockID":CARRIER}))
            .unwrap()
            .1
    };
    let old = rev();
    for invalid in [
        json!([]),
        json!([{"name":"X","color":"5"}]),
        json!([{"name":"Y","color":"2"}]),
        json!([{"name":"X","color":"2"},{"name":"X","color":"2"}]),
    ] {
        assert!(
            db.renderer_av_transactions_for(AV, &batch(json!([op(invalid)])), old)
                .is_err()
        );
        assert_eq!(rev(), old);
    }
    let add = op(json!([{"name":"Y","color":"4"},{"name":"X","color":"2"}]));
    let mut select = change_author("");
    select["data"] = json!({"type":"select","mSelect":[{"content":"Y","color":"4"}]});
    db.renderer_av_transactions_for(AV, &batch(json!([add, select])), old)
        .unwrap();
    let result = read(&db, "getAttributeView", json!({"id":AV}));
    let field = &result["av"]["keyValues"][1];
    assert_eq!(field["key"]["options"][0]["name"], "Y");
    assert_eq!(field["values"][0]["mSelect"][0]["content"], "Y");
}

#[test]
fn the_original_group_editor_needs_the_active_view_and_an_explicit_rule() {
    use obobsang::api::renderer::Editors;
    let mut doc = editable_av();
    let status = "20261025000000-status1";
    doc["keyIDs"].as_array_mut().unwrap().push(status.into());
    doc["keyValues"].as_array_mut().unwrap().push(json!({
        "key":{"id":status,"name":"状态","type":"mSelect","options":[{"name":"Green","color":"2"}]},
        "values":[{"id":"20261025000001-value00","keyID":status,"type":"mSelect","blockID":FIRST,"mSelect":[{"content":"Green","color":"2"}]}]
    }));
    doc["views"][0]["table"]["columns"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id":status}));
    let db = fixture(&doc);
    let mut editor = Editors::default();
    let render = json!({"id":AV,"blockID":CARRIER,"obobsangSession":"protyle"});
    let query = json!({"avID":AV,"blockID":CARRIER,"obobsangSession":"protyle","groupID":"","previousID":SECOND});
    let preview = "/api/av/getAttributeViewAddingBlockDefaultValues";
    assert_eq!(
        editor.view_preview(&db, preview, &query).unwrap()["code"],
        0
    );
    let group = json!({"avID":AV,"blockID":CARRIER,"obobsangSession":"protyle","ignoreRows":true,
        "group":{"field":status,"method":0,"range":null,"order":0,"hideEmpty":false}});
    assert!(editor.group_request(&group).is_err());
    editor
        .open(&db, &json!({"id":DOC,"obobsangSession":"protyle"}))
        .unwrap();
    assert!(editor.group_request(&group).is_err());
    editor.render_view(&db, &render).unwrap();
    assert!(editor.group_request(&query).is_err());
    let (write, refresh) = editor.group_request(&group).unwrap();
    editor.apply(&db, &write).unwrap();
    let result = editor.render_view(&db, &refresh).unwrap();
    assert_eq!(result["data"]["view"]["group"]["field"], status);
    editor.close("protyle");
    assert!(editor.group_request(&group).is_err());
}
