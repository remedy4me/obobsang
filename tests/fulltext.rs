use obobsang::{Draft, Store, search::Sessions};
use serde_json::{Value, json};
use std::{fs, path::Path};

const BOX: &str = "20251216120900-box0001";
const DOC: &str = "20251216120900-doc0001";
const HEAD: &str = "20251216120901-hea0001";
const PARA: &str = "20251216120902-par0001";
const API: &str = "/api/search/fullTextSearchBlock";

fn fixture(root: &Path) -> (Store, i64) {
    let data = root.join("data");
    let book = data.join(BOX);
    fs::create_dir_all(book.join(".siyuan")).unwrap();
    fs::write(book.join(".siyuan/conf.json"), r#"{"name":"资料"}"#).unwrap();
    let doc = json!({"ID":DOC,"Type":"NodeDocument","Spec":"2","Properties":{"title":"开发日志","memo":"privateMemo","tags":"日志/阶段"},
        "Children":[{"ID":HEAD,"Type":"NodeHeading","HeadingLevel":2,"Properties":{"alias":"日程","memo":"privateMemo"},
        "Children":[{"Type":"NodeText","Data":"春季计划"}]},
        {"ID":PARA,"Type":"NodeParagraph","Children":[{"Type":"NodeText","Data":"计划 <script> & Rust 2026 🌏 "},
        {"Type":"NodeTextMark","TextMarkType":"block-ref","TextMarkBlockRefID":HEAD,"TextMarkTextContent":"标题引用"},
        {"Type":"NodeTextMark","TextMarkType":"a","TextMarkAHref":"siyuan://blocks/20251216120903-doc0002?focus=1","TextMarkTextContent":"链接"}]}]});
    fs::write(book.join(format!("{DOC}.sy")), doc.to_string()).unwrap();
    let mut db = Store::open(root.join("notes.sqlite")).unwrap();
    db.import_workspace(&data).unwrap();
    let id = db.tree(2).unwrap()[0].id;
    (db, id)
}
fn lookup(db: &Store, body: Value) -> Value {
    let mut result = db.api(API, &body);
    assert_eq!(result["code"], 0, "{body}: {result}");
    assert!(!result.to_string().contains("privateMemo"));
    result["data"].take()
}
#[test]
fn real_blocks_marking_redaction_paging_and_scope() {
    let tmp = tempfile::tempdir().unwrap();
    let (db, _) = fixture(tmp.path());
    let one = lookup(&db, json!({"query":"计划","orderBy":1,"pageSize":1}));
    assert_eq!(one["matchedBlockCount"], 2);
    assert_eq!(one["matchedRootCount"], 1);
    assert_eq!(one["pageCount"], 2);
    assert_eq!(one["blocks"][0]["id"], HEAD);
    assert_eq!(one["blocks"][0]["refCount"], 1);
    let two = lookup(
        &db,
        json!({"query":"计划","orderBy":1,"pageSize":1,"page":2}),
    );
    assert_eq!(two["blocks"][0]["id"], PARA);
    assert!(
        two["blocks"][0]["content"]
            .as_str()
            .unwrap()
            .contains("<mark>计划</mark> &lt;script&gt; &amp;")
    );
    let group = lookup(
        &db,
        json!({"query":"计划","groupBy":1,"paths":[format!("{BOX}/{DOC}.sy")]}),
    );
    assert_eq!(group["blocks"][0]["id"], DOC);
    assert_eq!(group["blocks"][0]["children"].as_array().unwrap().len(), 2);
    for q in [
        json!({"query":"privateMemo"}),
        json!({"query":"计划","paths":["20251216120900-box0002"]}),
        json!({"query":"计划","types":{"heading":true},"subTypes":{"heading":{"h1":true}}}),
    ] {
        assert_eq!(lookup(&db, q)["matchedBlockCount"], 0);
    }
    for (q, key) in [
        (json!({"query":"春季 Rust"}), DOC),
        (json!({"query":"alias:日程 OR 不存在","method":1}), HEAD),
        (json!({"query":"计划 NOT 春季","method":1}), PARA),
        (json!({"query":"(?i)rust [0-9]{4}","method":3}), PARA),
        (json!({"query":"🌏"}), PARA),
        (json!({"query":HEAD}), HEAD),
    ] {
        let result = lookup(&db, q.clone());
        assert_eq!(result["blocks"][0]["id"], key, "{q}: {result}");
    }
}
#[test]
fn reject_unsafe_modes_unbounded_inputs_and_invalid_desktop_syntax() {
    let tmp = tempfile::tempdir().unwrap();
    let (db, _) = fixture(tmp.path());
    for q in [
        json!({"method":2,"query":"SELECT * FROM blocks"}),
        json!({"method":4,"query":"计划"}),
        json!({"query":"x".repeat(4097)}),
        json!({"query":"x","pageSize":513}),
        json!({"query":"x","page":i64::MAX}),
        json!({"query":"计划","paths":["/etc/passwd"]}),
        json!({"query":"x\u{0}y"}),
    ] {
        assert_ne!(db.api(API, &q)["code"], 0, "{q}");
    }
    for q in [
        json!({"method":3,"query":"["}),
        json!({"method":1,"query":"((foo"}),
        json!({"method":1,"query":"memo:privateMemo"}),
    ] {
        assert!(db.full_search(&q).is_err(), "{q}");
    }
    assert_eq!(
        lookup(&db, json!({"query":"x' OR 1=1 --"}))["matchedBlockCount"],
        0
    );
    assert_eq!(lookup(&db, json!({"query":"计划"}))["matchedBlockCount"], 2);
}
#[test]
fn desktop_sessions_track_external_commits_and_do_not_persist_or_leak_local_drafts() {
    let tmp = tempfile::tempdir().unwrap();
    let (db, _) = fixture(tmp.path());
    let path = tmp.path().join("notes.sqlite");
    let snapshot = || {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.query_row("SELECT group_concat(sql) FROM sqlite_schema", [], |r| {
            r.get::<_, String>(0)
        })
        .unwrap()
    };
    let initial = snapshot();
    let sessions = Sessions::default();
    let first = sessions.open("a").unwrap();
    let other = sessions.open("b").unwrap();
    let request = json!({"query":"needle","book":1});
    assert_eq!(
        first.query(&path, &request).unwrap()["matchedBlockCount"],
        0
    );
    let note = db
        .create(
            1,
            Draft {
                title: "draft".into(),
                body: "Needle".into(),
            },
        )
        .unwrap();
    assert_eq!(
        first.query(&path, &request).unwrap()["blocks"][0]["note"],
        note
    );
    assert_eq!(lookup(&db, request.clone())["matchedBlockCount"], 0);
    assert_eq!(
        other.query(&path, &request).unwrap()["matchedBlockCount"],
        1
    );
    db.save(
        note,
        db.get(note).unwrap().revision,
        Draft {
            title: "needle".into(),
            body: "replacement".into(),
        },
    )
    .unwrap();
    assert_eq!(
        first.query(&path, &request).unwrap()["blocks"][0]["type"],
        "NodeDocument"
    );
    sessions.close("a");
    assert!(first.query(&path, &request).is_err());
    let reopened = sessions.open("a").unwrap();
    assert_eq!(
        reopened.query(&path, &request).unwrap()["matchedBlockCount"],
        1
    );
    db.trash(note, db.get(note).unwrap().revision, true)
        .unwrap();
    assert_eq!(
        other.query(&path, &request).unwrap()["matchedBlockCount"],
        0
    );
    sessions.close("a");
    sessions.close("b");
    db.clear_full_search();
    assert_eq!(snapshot(), initial);
}

#[test]
fn desktop_markdown_blocks_are_navigable_in_a_local_book() {
    use obobsang::{attributes::AttributePatch, md_import::TextFile};
    let db = Store::open(":memory:").unwrap();
    let note = db
        .import_text(
            1,
            vec![TextFile {
                name: "阅读记录.md".into(),
                content: "## 暮色笔记\n\n一段 **加粗** 正文".into(),
            }],
        )
        .unwrap()[0];
    let rev = db.get(note).unwrap().revision;
    let attrs = db.attributes(note, rev).unwrap();
    db.save_attributes(
        note,
        rev,
        vec![AttributePatch {
            block: attrs[0].block.clone(),
            values: [("alias".into(), Some("别名一,别名二".into()))].into(),
        }],
    )
    .unwrap();
    let run = |body: Value| db.full_search(&body).unwrap();
    let multi = run(json!({"query":"暮色 正文"}));
    assert_eq!(multi["docMode"], true);
    assert_eq!(multi["blocks"][0]["note"], note);
    assert_eq!(
        run(json!({"method":1,"query":"alias:别名一"}))["blocks"][0]["alias"],
        "<mark>别名一</mark>,别名二"
    );
    let re = run(json!({"method":3,"query":r"加.\s*正文"}));
    assert_eq!(re["blocks"][0]["type"], "NodeParagraph");
    let grouped = run(
        json!({"method":1,"query":"暮色 OR 不存在","groupBy":1,"orderBy":5,"types":{"heading":true},"subTypes":{"heading":{"h2":true}}}),
    );
    let hit = &grouped["blocks"][0]["children"][0];
    assert_eq!(hit["local"], false);
    assert_eq!(hit["id"], attrs[1].block);
    assert_eq!(hit["content"], "<mark>暮色</mark>笔记");
}

#[test]
fn invalid_links_tags_and_paths_track_active_notes_and_moves() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut db, root) = fixture(tmp.path());
    let refs = "/api/search/listInvalidBlockRefs";
    let tags = "/api/search/searchTag";
    assert_eq!(db.api(refs, &json!({}))["data"]["blocks"][0]["id"], PARA);
    assert_eq!(
        db.api(tags, &json!({"k":"日 阶"}))["data"]["tags"],
        json!(["<mark>日</mark>志/<mark>阶</mark>段"])
    );
    let doc = json!({"ID":"20251216120903-doc0002","Type":"NodeDocument","Spec":"2","Properties":{"title":"新父级"},"Children":[]});
    let parent = db.import(2, vec![doc.to_string()]).unwrap()[0];
    assert_eq!(db.api(refs, &json!({}))["data"]["matchedBlockCount"], 0);
    db.move_note(root, db.get(root).unwrap().revision, Some(parent), 2)
        .unwrap();
    let q = json!({"query":HEAD});
    assert_eq!(
        lookup(&db, q.clone())["blocks"][0]["hPath"],
        "/新父级/开发日志"
    );
    let before = db.get(parent).unwrap();
    db.save(
        parent,
        before.revision,
        Draft {
            title: "已改名".into(),
            body: before.body,
        },
    )
    .unwrap();
    assert_eq!(lookup(&db, q)["blocks"][0]["hPath"], "/已改名/开发日志");
    db.trash(root, db.get(root).unwrap().revision, true)
        .unwrap();
    assert_eq!(db.api(tags, &json!({"k":""}))["data"]["tags"], json!([]));
}

#[test]
fn a_warm_index_stops_serving_a_notebook_closed_or_retired_elsewhere() {
    use obobsang::book_state::Change;
    let dir = tempfile::tempdir().unwrap();
    let (owner, id) = fixture(dir.path());
    let path = dir.path().join("notes.sqlite");
    let reader = Store::read_only(&path).unwrap();
    let ui = Sessions::default().open("preview").unwrap();
    let request = json!({"query":"Rust"});
    let check = |count| {
        assert_eq!(lookup(&reader, request.clone())["matchedBlockCount"], count);
        let rows = ui.query(&path, &request).unwrap();
        assert_eq!(rows["matchedBlockCount"], count);
        if count == 1 {
            assert_eq!(rows["blocks"][0]["note"], id);
        }
    };
    check(1);
    for (action, count) in [
        (Change::Close, 0),
        (Change::Open, 1),
        (Change::Trash, 0),
        (Change::Restore, 1),
    ] {
        owner
            .change_book(2, &owner.book_catalog().unwrap().stamp, action)
            .unwrap();
        check(count);
    }
}
