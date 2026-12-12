use obobsang::Store;
use serde_json::{Value, json};
use std::{fs, path::Path};

const RESOLVE: &str = "/api/filetree/resolveDocPath";
const BOOK: &str = "20261022120000-rawbox1";
const PARENT: &str = "20261023010000-parent1";
const CHILD: &str = "20261023010001-child01";
const BLOCK: &str = "20261023010003-para001";
const SLASH: &str = "20261026000003-slash01";
const ELSEWHERE: &str = "20261023010002-missing";
const ROOT_REV: &str = "1:ae37c619bae539e53ad47e3fe23b70b786e1ce540f647c4d5b9602ea3c2bb686";
const PARENT_REV: &str = "1:68981d3ffb6a5db64160637a19a047368b6fd71197055ae0953dae9fe56ca296";

fn add(dir: &Path, id: &str, title: &str) {
    let mut doc = json!({"ID":id,"Type":"NodeDocument","Spec":"2","Properties":{"id":id,"title":title},"Children":[]});
    if id == CHILD {
        doc["Children"] = json!([{"Type":"NodeParagraph","ID":BLOCK,"Children":[]}]);
    }
    if title.contains('/') {
        doc["Spec"] = json!("6");
    }
    if title == "无标题" {
        doc["Properties"]["custom-sy-title-empty"] = json!("true");
    }
    fs::create_dir_all(dir).unwrap();
    fs::write(dir.join(format!("{id}.sy")), format!("\u{feff}{doc}")).unwrap();
}

fn fixture(dir: &Path) {
    for book in [BOOK, "20261022120001-rawbox2"] {
        let conf = dir.join(book).join(".siyuan");
        fs::create_dir_all(&conf).unwrap();
        fs::write(
            conf.join("conf.json"),
            json!({"name":book,"closed":false}).to_string(),
        )
        .unwrap();
    }
    add(&dir.join("20261022120001-rawbox2"), ELSEWHERE, "A");
    let root = dir.join(BOOK);
    add(&root, PARENT, "A");
    add(&root.join(PARENT), CHILD, "B");
    add(&root, SLASH, "A/B");
    add(&root, "20261026000005-empty01", "无标题");
    add(&root.join(PARENT), "20261023010005-dupe001", "同名");
    add(&root.join(PARENT), "20261023010004-dupe000", "同名");
}

fn req(segments: Value) -> Value {
    json!({"notebook":BOOK,"start":{"kind":"root"},"segments":segments})
}
fn data(db: &Store, body: Value) -> Value {
    let mut result = db.api(RESOLVE, &body);
    assert_eq!(result["code"], 0, "{result}");
    result["data"].take()
}

#[test]
fn exact_paths_match_native_kernel_and_document_revisions() {
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("data");
    fixture(&source);
    let path = tmp.path().join("db");
    Store::open(&path)
        .unwrap()
        .import_workspace(&source)
        .unwrap();
    let db = Store::read_only(path).unwrap();
    let start = json!({"notebook":BOOK,"id":null,"revision":ROOT_REV});
    assert_eq!(
        data(&db, req(json!([]))),
        json!({"start":start,"status":"resolved","nextIndex":0,
        "resolved":null,"candidates":[],"candidatesTruncated":false,"nameConditions":[]})
    );
    let docs = db.api(
        "/api/filetree/getDocPaths",
        &json!({"notebook":BOOK,"ids":[PARENT,CHILD,SLASH]}),
    );
    let paths = &docs["data"]["documents"];
    let nested = data(&db, req(json!(["A", "B"])));
    assert_eq!(
        nested,
        json!({"start":start,"status":"resolved","nextIndex":2,
        "resolved":paths[1],"candidates":[],"candidatesTruncated":false,"nameConditions":[
            {"parentID":null,"title":"A","expectedID":PARENT},
            {"parentID":PARENT,"title":"B","expectedID":CHILD}
        ]})
    );
    let slash = data(&db, req(json!(["A/B"])));
    assert_eq!(slash["resolved"], paths[2]);
    assert_eq!(slash["resolved"]["depth"], 1);
    assert_eq!(
        slash["resolved"]["revision"],
        "1:ff58ad65e25688e028a2a9cdbd9a50b6dd50282d4d9a1a88da062897ee842fcf"
    );
    let mut request = req(json!(["B"]));
    request["start"] = json!({"kind":"document","id":PARENT});
    let relative = data(&db, request.clone());
    assert_eq!(
        relative["start"],
        json!({"notebook":BOOK,"id":PARENT,"revision":PARENT_REV})
    );
    assert_eq!(relative["resolved"], paths[1]);
    assert_eq!(relative["nextIndex"], 1);
    request["segments"] = json!([]);
    assert_eq!(data(&db, request)["resolved"], paths[0]);
    for title in ["a", "无标题", "B", "A/", "A👩‍💻", "a　b"] {
        let missing = data(&db, req(json!([title])));
        assert_eq!(missing["status"], "missing");
        assert_eq!(missing["resolved"], Value::Null);
    }
}

#[test]
fn missing_and_ambiguous_stop_at_first_unresolved_segment() {
    let dir = tempfile::tempdir().unwrap();
    fixture(dir.path());
    let mut db = Store::open(":memory:").unwrap();
    db.import_workspace(dir.path()).unwrap();
    let missing = data(&db, req(json!(["A", "C", "D"])));
    assert_eq!(missing["status"], "missing");
    assert_eq!(missing["nextIndex"], 1);
    assert_eq!(missing["resolved"]["id"], PARENT);
    assert_eq!(
        missing["nameConditions"][1],
        json!({"parentID":PARENT,"title":"C","expectedID":null})
    );
    let ambiguous = data(&db, req(json!(["A", "同名", "D"])));
    assert_eq!(ambiguous["status"], "ambiguous");
    assert_eq!(ambiguous["nextIndex"], 1);
    assert_eq!(ambiguous["resolved"], missing["resolved"]);
    assert_eq!(
        ambiguous["nameConditions"],
        json!([missing["nameConditions"][0]])
    );
    assert_eq!(ambiguous["candidatesTruncated"], false);
    assert_eq!(ambiguous["candidates"][0]["id"], "20261023010004-dupe000");
    assert_eq!(ambiguous["candidates"][1]["id"], "20261023010005-dupe001");
    assert_eq!(
        ambiguous["candidates"][0]["revision"],
        "1:f0a6537a72f48b8f34b246647c37378f549487ed81df6381dad585ee6e63684a"
    );
    for id in [BLOCK, ELSEWHERE, "20261023010006-absent1"] {
        let mut request = req(json!([]));
        request["start"] = json!({"kind":"document","id":id});
        assert_eq!(
            db.api(RESOLVE, &request),
            json!({"code":-1,"msg":format!("parent document is unavailable in notebook [{BOOK}]"),"data":{"reason":"parentUnavailable"}})
        );
    }
    let note = db
        .launch_target(&format!("siyuan://blocks/{PARENT}"))
        .unwrap()
        .id;
    db.trash(note, 1, true).unwrap();
    assert_eq!(data(&db, req(json!(["A"])))["status"], "missing");
    assert_eq!(data(&db, req(json!(["B"])))["resolved"]["id"], CHILD);
}

#[test]
fn caps_candidates_at_first_128_ids() {
    let dir = tempfile::tempdir().unwrap();
    fixture(dir.path());
    for n in (0..129).rev() {
        add(
            &dir.path().join(BOOK),
            &format!("20261026000007-dupe{n:03}"),
            "many",
        );
    }
    let mut db = Store::open(":memory:").unwrap();
    db.import_workspace(dir.path()).unwrap();
    let result = data(&db, req(json!(["many"])));
    assert_eq!(result["status"], "ambiguous");
    assert_eq!(result["candidatesTruncated"], true);
    assert_eq!(result["candidates"].as_array().unwrap().len(), 128);
    assert_eq!(result["candidates"][127]["id"], "20261026000007-dupe127");
    assert_eq!(result["nameConditions"], json!([]));
}

#[test]
fn validates_titles_and_start_before_resolving_anything() {
    let db = Store::open(":memory:").unwrap();
    for title in [
        ".",
        "..",
        " bad",
        "bad ",
        "a\nb",
        "a\u{00a0}b",
        "a\u{200b}b",
        "\u{e000}",
        "__@ZWJ@__",
        &"🧪".repeat(513),
    ] {
        assert_eq!(
            db.api(RESOLVE, &req(json!(["not found", title]))),
            json!({"code":-1,"msg":"invalid document title","data":{"reason":"invalidTitle"}})
        );
    }
    assert_eq!(
        db.api(RESOLVE, &req(json!([""])))["msg"],
        "empty ancestor title requires a document ID"
    );
    assert_eq!(
        db.api(RESOLVE, &req(json!(vec!["abc"; 129])))["msg"],
        "segments must contain at most 128 titles"
    );
    assert_eq!(
        db.api(RESOLVE, &req(json!([1])))["msg"],
        "Field [segments] has an invalid type: element [0]: json: cannot unmarshal number into Go value of type string"
    );
    assert_eq!(
        db.api(RESOLVE, &json!({}))["msg"],
        "Field [notebook] is required"
    );
    for (start, msg) in [
        (
            json!({"kind":"root","id":PARENT}),
            "root start must not contain a document ID",
        ),
        (json!({"kind":"document"}), "invalid document path start"),
        (
            json!({"kind":"unknown"}),
            "Field [start] has an invalid type: Field [kind] has an invalid value",
        ),
        (json!(null), "Field [start] must not be null"),
    ] {
        let mut request = req(json!([]));
        request["start"] = start;
        assert_eq!(db.api(RESOLVE, &request)["msg"], msg);
    }
}

#[test]
fn unmaterialized_duplicate_cannot_be_reported_as_a_unique_match() {
    let db = Store::open(":memory:").unwrap();
    let book =
        db.api("/api/notebook/lsNotebooks", &json!({}))["data"]["notebooks"][0]["id"].clone();
    let create = || {
        db.create(
            1,
            obobsang::Draft {
                title: "native".into(),
                body: "sample".into(),
            },
        )
        .unwrap()
    };
    let first = create();
    let known = db.document(first, 1).unwrap()["ID"].clone();
    let mut query = req(json!(["native"]));
    query["notebook"] = book;
    assert_eq!(data(&db, query.clone())["resolved"]["id"], known);
    let duplicate = create();
    assert_eq!(
        db.api(RESOLVE, &query)["data"]["reason"],
        "indexUnavailable"
    );
    assert!(!db.get(duplicate).unwrap().structured);
    db.document(duplicate, 1).unwrap();
    assert_eq!(data(&db, query)["status"], "ambiguous");
}

#[test]
fn rich_title_matches_visible_summary_as_a_single_segment() {
    let dir = tempfile::tempdir().unwrap();
    fixture(dir.path());
    fs::write(
        dir.path().join(BOOK).join("20261025000000-title01.sy"),
        include_str!("fixtures/rich-title.sy"),
    )
    .unwrap();
    let mut db = Store::open(":memory:").unwrap();
    db.import_workspace(dir.path()).unwrap();
    let response = data(&db, req(json!(["计划 A/B & 预算x+y注正文"])));
    assert_eq!(response["resolved"]["title"]["format"], "inline-ast");
    assert_eq!(
        response["resolved"]["revision"],
        "1:31ea8aebddeee57645f82b8a0400bc860d698b2c9feb2fa216a1b2e7ba16ec23"
    );
}

#[test]
fn slash_title_revisions_follow_native_upgrade_without_rewriting_legacy_sources() {
    let tmp = tempfile::tempdir().unwrap();
    fixture(tmp.path());
    let dir = tmp.path().join(BOOK);
    let file = dir.join(format!("{SLASH}.sy"));
    let raw = json!({"ID":SLASH, "Type":"NodeDocument","Spec":"2",
        "Properties":{"id":SLASH,"title":"A/B"},"Children":[]})
    .to_string();
    fs::write(&file, &raw).unwrap();
    let profile = tempfile::tempdir().unwrap();
    let sqlite = profile.path().join("title.sqlite");
    let mut db = Store::open(&sqlite).unwrap();
    let book = db.import_workspace(tmp.path()).unwrap().books[0];
    let row = db
        .tree(book)
        .unwrap()
        .into_iter()
        .find(|i| i.title == "A/B")
        .unwrap()
        .id;
    drop(db);
    let db = Store::read_only(&sqlite).unwrap();
    let legacy = data(&db, req(json!(["A/B"])));
    // Same version as the native Spec 6 document with the same identity.
    assert_eq!(
        legacy["resolved"]["revision"],
        "1:ff58ad65e25688e028a2a9cdbd9a50b6dd50282d4d9a1a88da062897ee842fcf"
    );
    assert_eq!(db.original(row).unwrap(), raw);
    // The in-memory display projection also upgrades. Stored structure and
    // the original bytes must both remain at the input version.
    assert_eq!(db.document(row, 1).unwrap()["Spec"], "6");
    let conn =
        rusqlite::Connection::open_with_flags(&sqlite, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .unwrap();
    let stored: String = conn
        .query_row("SELECT structure FROM notes WHERE id=?", [row], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(stored, raw);
    assert_eq!(fs::read_to_string(file).unwrap(), raw);
}
