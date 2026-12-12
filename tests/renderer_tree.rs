use obobsang::Store;
use serde_json::{Value, json};

const A: &str = "20251229084023-rendera";
const B: &str = "20251229084023-renderb";
const C: &str = "20251229084023-renderc";
const CREATE: &str = "filetree/createDocByParent";

fn call(db: &Store, path: &str, body: Value, write: bool) -> Value {
    db.renderer_tree(&format!("/api/{path}"), &body, write)
        .unwrap()
}
fn ok(db: &Store, path: &str, body: Value) -> Value {
    let mut response = call(db, path, body, true);
    assert_eq!(response["code"], 0, "{path} {response}");
    response["data"].take()
}
fn reject(db: &Store, path: &str, body: Value) -> Value {
    let response = call(db, path, body, true);
    assert_eq!(response["code"], -1, "{path} {response}");
    response["data"].clone()
}
fn local() -> (Store, String) {
    let db = Store::open(":memory:").unwrap();
    let list = call(&db, "notebook/lsNotebooks", json!({}), false);
    let id = list["data"]["notebooks"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    (db, id)
}
fn create(book: &str, id: &str, parent: Option<&str>, title: &str) -> Value {
    json!({"notebook":book,"parentID":parent,"id":id,"title":{"format":"plain","text":title},"markdown":"","listDocTree":true})
}
fn range(db: &Store, book: &str, parent: &str) -> Value {
    ok(
        db,
        "filetree/listDocTreeRange",
        json!({"notebook":book,"parentID":parent,"offset":0,"limit":512}),
    )
}

#[test]
fn plans_are_bound_to_the_notebook_parent_and_expected_names() {
    let (db, book) = local();
    let mut plan = ok(
        &db,
        "filetree/planDocCreate",
        json!({"notebook":book,"purpose":"document","id":A,"title":""}),
    );
    let step = &mut plan["steps"][0];
    step["listDocTree"] = json!(true);
    let mut stale = step.clone();
    stale["expectedTarget"]["revision"] = json!("outdated");
    assert_eq!(reject(&db, CREATE, stale)["reason"], "planChanged");
    let result = ok(&db, CREATE, step.clone());
    assert_eq!(
        result["document"]["title"],
        json!({"format":"plain","text":"Untitled","empty":true})
    );
    assert_eq!(
        reject(&db, CREATE, step.clone())["reason"],
        "documentIDConflict"
    );
    let mut child = create(&book, B, Some(A), "子文档");
    child["expectedParentRevision"] = result["document"]["revision"].clone();
    let rename = |title: &str| {
        ok(
            &db,
            "filetree/renameDoc",
            json!({"notebook":book,"path":format!("/{A}.sy"),"title":title}),
        )
    };
    rename("Untitled");
    assert_ne!(range(&db, &book, "")["files"][0]["titleEmpty"], true);
    rename("");
    assert_eq!(range(&db, &book, "")["files"][0]["titleEmpty"], true);
    rename("一 / A & B");
    assert_eq!(reject(&db, CREATE, child.clone())["reason"], "planChanged");
    child
        .as_object_mut()
        .unwrap()
        .remove("expectedParentRevision");
    child["nameConditions"] = json!([{"parentID":null,"title":"一 / A & B","expectedID":null}]);
    assert_eq!(reject(&db, CREATE, child.clone())["reason"], "planChanged");
    child["nameConditions"][0]["expectedID"] = json!(A);
    let created = ok(&db, CREATE, child);
    assert_eq!(created["document"]["displayPath"], "/一 / A & B/子文档");
    let mut unrelated = create(&book, C, None, "第三");
    unrelated["nameConditions"] = json!([{"parentID":A,"title":"子文档","expectedID":B}]);
    assert_eq!(reject(&db, CREATE, unrelated)["reason"], "planChanged");
    assert_eq!(range(&db, &book, A)["files"][0]["id"], B);
    assert_eq!(
        ok(
            &db,
            "filetree/locateDocTreeItem",
            json!({"notebook":book,"id":B})
        )["steps"][1]["parentID"],
        A
    );
    assert_eq!(
        ok(
            &db,
            "block/checkBlockRef",
            json!({"scope":"documents","paths":[format!("/{A}/{B}.sy")]})
        ),
        false
    );
}

#[test]
fn unchanged_original_rollback_stale_paths_and_recoverable_removal() {
    let t = tempfile::tempdir().unwrap();
    let source = t.path().join("source");
    let book = "20251229084023-rendert";
    let dir = source.join(book);
    std::fs::create_dir_all(dir.join(".siyuan")).unwrap();
    std::fs::write(
        dir.join(".siyuan/conf.json"),
        r#"{"name":"树","closed":false,"sortMode":6}"#,
    )
    .unwrap();
    let raw=json!({"ID":A,"Spec":"2","Type":"NodeDocument","Properties":{"id":A,"title":"保留","custom-flag":"a"},"Children":[]}).to_string();
    std::fs::write(dir.join(format!("{A}.sy")), &raw).unwrap();
    let mut db = Store::open(":memory:").unwrap();
    let row = db.import_workspace(&source).unwrap().books[0];
    let original = db.tree(row).unwrap()[0].id;
    let path = format!("/{A}.sy");
    ok(
        &db,
        "filetree/renameDoc",
        json!({"notebook":book,"path":path,"title":"新名"}),
    );
    assert!(!db.history(original).unwrap().is_empty());
    ok(&db, CREATE, create(book, B, Some(A), "子项"));
    ok(&db, CREATE, create(book, C, None, "独立"));
    let batch = json!({"paths":[format!("/{C}.sy"),path]});
    reject(
        &db,
        "filetree/removeDocs",
        json!({"paths":[format!("/{C}.sy"),path,format!("/{A}/{B}.sy")]}),
    );
    assert_eq!(db.tree(row).unwrap().len(), 3);
    let old = format!("/{A}/{B}.sy");
    ok(
        &db,
        "filetree/moveDocs",
        json!({"toNotebook":book,"toPath":"/","fromPaths":[old]}),
    );
    reject(
        &db,
        "filetree/removeDoc",
        json!({"notebook":book,"path":old}),
    );
    ok(&db, "filetree/removeDocs", batch);
    assert_eq!(db.list(Some(row), true, "", 0).unwrap().len(), 2);
    assert_eq!(
        reject(&db, CREATE, create(book, C, None, "其他"))["reason"],
        "documentIDConflict"
    );
    db.trash(original, db.get(original).unwrap().revision, false)
        .unwrap();
    let snapshot = t.path().join("snapshot");
    db.export_snapshot(row, &snapshot).unwrap();
    assert_eq!(
        std::fs::read_to_string(snapshot.join(book).join(format!("{A}.sy"))).unwrap(),
        raw
    );
    assert!(!snapshot.join(book).join(format!("{B}.sy")).exists());
}

#[test]
fn strict_capability_invalid_shapes_and_inactive_notebooks() {
    let (db, book) = local();
    let body = create(&book, A, None, "标题");
    let route = format!("/api/{CREATE}");
    assert_eq!(call(&db, CREATE, body.clone(), false)["code"], -1);
    assert_ne!(db.write_api(&route, &body)["code"], 0);
    assert_ne!(db.api(&route, &body)["code"], 0);
    assert!(
        db.renderer_tree("/api/filetree/getDoc", &body, true)
            .is_none()
    );
    assert!(
        db.renderer_tree("/api/block/updateBlock", &body, true)
            .is_none()
    );
    for patch in [
        json!({"id":book}),
        json!({"markdown":"[bad](file:///secret)"}),
        json!({"markdown":"x".repeat(65536)}),
        json!({"title":{"format":"inline-ast","text":"test"}}),
        json!({"id":"20251301040000-abcdefg"}),
        json!({"docCreateTemplatePath":"evil.md"}),
        json!({"listDocTree":1}),
        json!({"parentID":""}),
        json!({"nameConditions":[{}]}),
    ] {
        let mut request = body.clone();
        request
            .as_object_mut()
            .unwrap()
            .extend(patch.as_object().unwrap().clone());
        assert_eq!(reject(&db, CREATE, request)["commitState"], "none");
    }
    let mut missing = body.clone();
    missing.as_object_mut().unwrap().remove("parentID");
    reject(&db, CREATE, missing);
    assert_eq!(range(&db, &book, "")["total"], 0);
    ok(&db, "notebook/createNotebook", json!({"name":"其它"}));
    ok(&db, "notebook/closeNotebook", json!({"notebook":book}));
    reject(&db, CREATE, body.clone());
    ok(&db, "notebook/openNotebook", json!({"notebook":book}));
    ok(&db, CREATE, body);
    reject(&db, CREATE, create(&book, B, None, "标题"));
    reject(
        &db,
        "filetree/renameDoc",
        json!({"notebook":book,"path":format!("/{A}.sy"),"title":"不可提交","ifRevision":-3}),
    );
    assert_eq!(range(&db, &book, "")["files"][0]["name"], "标题");
}

#[test]
fn relative_insertion_and_drag_preview_use_full_sibling_order() {
    let (db, book) = local();
    ok(&db, CREATE, create(&book, A, None, "父"));
    ok(&db, CREATE, create(&book, B, Some(A), "子"));
    let mut request = create(&book, C, None, "第二");
    request["sortTargetID"] = json!(B);
    request["sortPosition"] = json!("after");
    reject(&db, CREATE, request.clone());
    assert_eq!(range(&db, &book, "")["total"], 1);
    request["sortTargetID"] = json!(A);
    ok(&db, CREATE, request);
    let query = |ids: Value, preview: bool| json!({"sourceIDs":ids,"position":"before","targetID":A,"respectSort":true,"preview":preview});
    let route = "filetree/reorderDocs";
    reject(
        &db,
        route,
        json!({"sourceIDs":[A],"targetID":B,"position":"before","respectSort":true}),
    );
    reject(&db, route, query(json!([C, C]), false));
    let first = || range(&db, &book, "")["files"][0]["id"].clone();
    assert_eq!(first(), A);
    assert_eq!(ok(&db, route, query(json!([C]), true))["changed"], true);
    assert_eq!(first(), A);
    assert_eq!(ok(&db, route, query(json!([C]), false))["changed"], true);
    assert_eq!(first(), C);
    assert_eq!(ok(&db, route, query(json!([C]), false))["changed"], false);
}
