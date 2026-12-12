use obobsang::{Draft, Store, blocks::Edit, md_import::TextFile};
use serde_json::{Value, json};

const MISSING: &str = "20200101000000-abcdefg";

fn query(db: &Store, path: &str, args: Value) -> Value {
    let response = db.api(&format!("/api/{path}"), &args);
    assert_eq!(response["code"], 0, "{response}");
    assert_eq!(response["msg"], "");
    response["data"].clone()
}

#[test]
fn notebook_and_block_paths_match_native_export() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("api.sqlite");
    let (parent, child, heading) = {
        let mut db = Store::open(&path).unwrap();
        let imported = db
            .import_text(
                1,
                vec![
                    TextFile {
                        name: "项目.md".into(),
                        content: "顶层文档".into(),
                    },
                    TextFile {
                        name: "计划.md".into(),
                        content: "## 下一步".into(),
                    },
                ],
            )
            .unwrap();
        db.move_note(imported[1], 2, Some(imported[0]), 1).unwrap();
        let root = db.document(imported[1], 3).unwrap();
        let parent = db.document(imported[0], 2).unwrap();
        db.export_current(1, &tmp.path().join("data")).unwrap();
        (
            parent["ID"].as_str().unwrap().to_owned(),
            root["ID"].as_str().unwrap().to_owned(),
            root["Children"][0]["ID"].as_str().unwrap().to_owned(),
        )
    };
    let db = Store::read_only(&path).unwrap();
    let books = query(&db, "notebook/lsNotebooks", json!({}));
    assert_eq!(books["boxDocEnabled"], false);
    let book = books["notebooks"][0]["id"].as_str().unwrap();
    let expected = format!("/{parent}/{child}.sy");
    assert!(
        tmp.path()
            .join("data")
            .join(book)
            .join(&expected[1..])
            .exists()
    );
    let args = json!({"id":heading});
    let info = query(&db, "block/getBlockInfo", args.clone());
    assert_eq!(
        info,
        json!({"rootID":child,"rootTitle":"计划","rootTitleEmpty":false,"rootIcon":"","box":book,"path":expected,"rootChildID":child})
    );
    assert_eq!(
        query(&db, "filetree/getPathByID", args.clone()),
        json!({"path":expected,"notebook":book})
    );
    assert_eq!(
        query(&db, "filetree/getHPathByID", args.clone()),
        "/项目/计划"
    );
    assert_eq!(
        query(&db, "filetree/getFullHPathByID", args.clone()),
        "我的笔记/项目/计划"
    );
    assert_eq!(query(&db, "block/checkBlockExist", args), true);
    let many = query(
        &db,
        "block/checkBlocksExist",
        json!({"ids":[child,heading,MISSING,"bad",7]}),
    );
    assert_eq!(many, json!({child:true,heading:true,MISSING:false}));
}

#[test]
fn kramdown_uses_block_reference_syntax_and_inline_attributes() {
    let db = Store::open(":memory:").unwrap();
    let id = db
        .create(
            1,
            Draft {
                title: "obobsang-child".into(),
                body: "obobsang-body".into(),
            },
        )
        .unwrap();
    let rev = db
        .edit(
            id,
            1,
            vec![
                Edit::Reference {
                    index: 0,
                    target: MISSING.into(),
                    label: "obobsang-anchor".into(),
                },
                Edit::Bookmark {
                    index: None,
                    label: "资料".into(),
                },
            ],
        )
        .unwrap();
    let root = db.document(id, rev).unwrap();
    let block = root["Children"][0]["ID"].as_str().unwrap();
    let doc = root["ID"].as_str().unwrap();
    let stamp = root["Properties"]["updated"].as_str().unwrap();
    let attrs = query(&db, "attr/getBlockAttrs", json!({"id":doc}));
    assert_eq!(attrs["bookmark"], "资料");
    assert_eq!(attrs["type"], "doc");
    let md = query(
        &db,
        "block/getBlockKramdown",
        json!({"id":block,"mode":"md"}),
    );
    let text = format!(
        "obobsang-body(({MISSING} \"obobsang-anchor\"))\n{{: id=\"{block}\" updated=\"{stamp}\"}}"
    );
    assert_eq!(md, json!({"id":block,"kramdown":text}));
    let docs = query(&db, "block/getBlockKramdowns", json!({"ids":[doc,block]}));
    assert_eq!(docs[block], text);
    assert_eq!(
        docs[doc],
        format!(
            "{text}\n\n{{: id=\"{doc}\" updated=\"{stamp}\" type=\"doc\" title=\"obobsang-child\" bookmark=\"资料\"}}"
        )
    );
    db.trash(id, rev, true).unwrap();
    assert_eq!(
        query(&db, "block/checkBlockExist", json!({"id":block})),
        false
    );
    assert_eq!(
        query(&db, "attr/getBlockAttrs", json!({"id":doc})),
        json!({})
    );
}

#[test]
fn markdown_tasks_code_and_quotes() {
    let db = Store::open(":memory:").unwrap();
    let id=db.import_text(1,vec![TextFile{name:"测试.md".into(),content:"> **native-bold**\n\n- [x] native-task\n- [ ] native-open\n\n```rust\nlet x = 42;\n```".into()}]).unwrap()[0];
    let root = db.document(id, 2).unwrap();
    let md = query(&db, "block/getBlockKramdown", json!({"id":root["ID"]}));
    let text = md["kramdown"].as_str().unwrap();
    for expected in [
        "> **native-bold**",
        "[X] native-task",
        "[ ] native-open",
        "```rust\nlet x = 42;\n```",
    ] {
        assert!(text.contains(expected), "{text}");
    }
}

#[test]
fn missing_invalid_and_unsupported_requests_cannot_write() {
    let db = Store::open(":memory:").unwrap();
    let id = db
        .create(
            1,
            Draft {
                title: "untouched".into(),
                body: String::new(),
            },
        )
        .unwrap();
    for (path, args) in [
        ("block/getBlockInfo", json!({})),
        ("block/getBlockInfo", json!({"id":42})),
        ("block/getBlockInfo", json!({"id":MISSING})),
        (
            "block/getBlockKramdown",
            json!({"id":MISSING,"mode":"textmark"}),
        ),
        ("notebook/lsNotebooks", json!({"flashcard":true})),
        ("filetree/getHPathByID", json!({"id":"bad"})),
        ("block/deleteBlock", json!({"id":MISSING})),
    ] {
        let response = db.api(&format!("/api/{path}"), &args);
        assert_eq!(response["code"], -1, "{response}");
        assert!(response["data"].is_null());
        assert!(!response["msg"].as_str().unwrap().is_empty());
    }
    // This route now exists. Like the native API it returns a query error
    // for tables outside the public projection, never internal note rows.
    assert_eq!(
        db.api("/api/query/sql", &json!({"stmt":"SELECT * FROM notes"})),
        json!({"code":1,"data":null,"msg":"no such table: notes"})
    );
    let note = db.get(id).unwrap();
    assert!(!note.structured && !note.trash);
    assert_eq!(note.revision, 1);
    assert_eq!(
        query(&db, "block/checkBlockExist", json!({"id":"bad"})),
        false
    );
    assert_eq!(
        query(&db, "attr/getBlockAttrs", json!({"id":MISSING})),
        json!({})
    );
}

#[test]
fn api_returns_decoded_attributes_but_kramdown_keeps_escaped_source() {
    let mut db = Store::open(":memory:").unwrap();
    let id = "20261023000000-title01";
    let raw = json!({"Type":"NodeDocument","Spec":"6","ID":id,"Children":[],
        "Properties":{"id":id,"title":"计划 / A &amp; B &lt;测试&gt;","custom-x":"&amp;lt; &#47; &sol;"}});
    db.import(1, vec![raw.to_string()]).unwrap();
    let args = json!({"id":id});
    let fields = query(&db, "attr/getBlockAttrs", args.clone());
    assert_eq!(fields["title"], "计划 / A & B <测试>");
    assert_eq!(fields["custom-x"], "&lt; / /");
    let kramdown = query(&db, "block/getBlockKramdown", args);
    assert!(
        kramdown["kramdown"]
            .as_str()
            .unwrap()
            .contains("计划 / A &amp; B &lt;测试&gt;")
    );
}
