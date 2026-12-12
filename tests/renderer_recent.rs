use obobsang::{Store, blocks::Edit, book_state::Change, renderer_recent::RendererRecent};
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use std::fs;
use tempfile::{TempDir, tempdir};

const BOX: &str = "20261020120000-bench01";
const DOC: &str = "20261020123000-d005000";
const OTHER: &str = "20261020123001-d005001";
const HEADING: &str = "20261020123003-h005001";
const SECOND: &str = "20261020123004-h005002";
struct Test {
    tmp: TempDir,
    store: Store,
    book: i64,
    one: i64,
}
impl Test {
    fn new() -> Self {
        let tmp = tempdir().unwrap();
        let source = tmp.path().join("source");
        let dir = source.join("data").join(BOX);
        fs::create_dir_all(dir.join(".siyuan")).unwrap();
        fs::write(
            dir.join(".siyuan/conf.json"),
            r#"{"name":"测试","encrypted":false}"#,
        )
        .unwrap();
        for (id, h, title, icon) in [
            (DOC, HEADING, "第一篇", "1f4d8"),
            (OTHER, SECOND, "第二篇", "<img onerror=x>"),
        ] {
            let raw = json!({"ID":id,"Type":"NodeDocument","Spec":"2","Properties":{"title":title,"updated":&id[..14],"icon":icon},"Children":[
                {"ID":h,"Type":"NodeHeading","HeadingLevel":1,"Children":[{"Type":"NodeText","Data":"原有段落"}]}]});
            fs::write(dir.join(format!("{id}.sy")), raw.to_string()).unwrap();
        }
        let mut store = Store::open(tmp.path().join("notes.sqlite")).unwrap();
        let book = store.import_workspace(&source).unwrap().books[0];
        let one = store
            .list(Some(book), false, "", 0)
            .unwrap()
            .into_iter()
            .find(|s| s.title == "第一篇")
            .unwrap()
            .id;
        Self {
            tmp,
            store,
            book,
            one,
        }
    }
    fn config(&self) -> RendererRecent {
        RendererRecent::new(self.tmp.path()).unwrap()
    }
    fn request(&self, ep: &str, args: Value) -> Value {
        let path = if ep.starts_with("history/") {
            format!("/api/{ep}")
        } else {
            format!("/api/storage/{ep}")
        };
        self.config()
            .handle(&self.store, &path, &args)
            .unwrap()
            .unwrap()
    }
    fn data(&self, ep: &str, args: Value) -> Value {
        let mut r = self.request(ep, args);
        assert_eq!(r["code"], 0, "{ep} {r}");
        r["data"].take()
    }
    fn deny(&self, ep: &str, args: Value) {
        assert_eq!(self.request(ep, args)["code"], -1, "{ep}")
    }
    fn change(&self, change: Change) {
        let stamp = self.store.book_catalog().unwrap().stamp;
        self.store.change_book(self.book, &stamp, change).unwrap();
    }
    fn recent(&self, sort: &str) -> Value {
        self.data("getRecentDocs", json!({"sortBy":sort}))
    }
}
#[test]
fn visits_resolve_current_titles_and_ignore_unknown_documents() {
    let t = Test::new();
    assert_eq!(t.recent("openAt"), json!([]));
    assert_eq!(
        t.recent("created")[0],
        json!({"rootID":OTHER,"title":"第二篇"})
    );
    assert_eq!(t.recent("updated")[1]["icon"], "1f4d8");
    for id in [HEADING, "20261020220000-unknown", "not-an-id"] {
        t.data("updateRecentDocOpenTime", json!({"rootID":id}));
    }
    assert_eq!(t.recent("viewedAt"), json!([]));
    t.data("updateRecentDocOpenTime", json!({"rootID":DOC}));
    t.data("updateRecentDocViewTime", json!({"rootID":OTHER}));
    assert_eq!(t.recent("viewedAt")[0]["rootID"], OTHER);
    assert_eq!(t.recent("openAt").as_array().unwrap().len(), 1);
    t.data(
        "batchUpdateRecentDocCloseTime",
        json!({"rootIDs":[DOC,DOC,OTHER]}),
    );
    assert_eq!(t.recent("closedAt").as_array().unwrap().len(), 2);
    t.data("updateRecentDocViewTime", json!({"rootID":DOC}));
    assert_eq!(t.recent("closedAt")[0]["rootID"], OTHER);
    assert_eq!(t.recent("openAt")[0]["title"], "第一篇");
    t.change(Change::Close);
    assert_eq!(t.recent("openAt"), json!([]));
    assert_eq!(t.recent("updated"), json!([]));
    t.change(Change::Open);
    assert_eq!(t.recent("openAt")[0]["rootID"], DOC);
    t.data("clearRecentDocs", json!({}));
    assert_eq!(t.recent("openAt"), json!([]));
    assert_eq!(t.recent("created").as_array().unwrap().len(), 2);
    let aux = fs::read(t.tmp.path().join("renderer-recent.sqlite")).unwrap();
    for text in ["unknown", "第二篇", "第一篇", "原有段落"] {
        assert!(!aux.windows(text.len()).any(|s| s == text.as_bytes()));
    }
}
#[test]
fn scoped_criteria_and_views_survive_reopen_but_not_cross_document_injection() {
    let t = Test::new();
    let value = json!({"expandIds":[HEADING]});
    t.data("setOutlineStorage", json!({"docID":DOC,"val":value}));
    t.deny(
        "setOutlineStorage",
        json!({"docID":DOC,"val":{"expandIds":[SECOND]}}),
    );
    assert_eq!(t.data("getOutlineStorage", json!({"docID":DOC})), value);
    let criterion = json!({"name":"待读","idPath":[format!("{BOX}/{DOC}.sy")],"k":"内容","types":{"document":true},"method":1});
    t.data("setCriterion", json!({"criterion":criterion}));
    assert_eq!(
        t.data("getCriteria", json!({}))[0]["types"]["paragraph"],
        false
    );
    for invalid in [
        json!({"name":"待读","method":2}),
        json!({"name":"待读","idPath":["../../../x"]}),
        json!({"name":"待读","method":4}),
    ] {
        t.deny("setCriterion", json!({"criterion":invalid}));
    }
    assert_eq!(t.data("getCriteria", json!({}))[0]["k"], "内容");
    let key = format!("backlink:pin:{DOC}");
    let fields = json!({"section:backlink":false,"foldedBlockTypes":["NodeParagraph"]});
    t.data("patchViewState", json!({"key":key,"values":fields}));
    t.deny(
        "patchViewState",
        json!({"key":key,"values":{"section:backlink":true,"__proto__":{}}}),
    );
    assert_eq!(t.data("getViewState", json!({"key":key})), fields);
    let patch =
        json!({"key":key,"values":{"section:backlink":true},"removeKeys":["foldedBlockTypes"]});
    assert_eq!(
        t.data("patchViewState", patch),
        json!({"section:backlink":true})
    );
    t.change(Change::Close);
    assert_eq!(t.data("getCriteria", json!({})), json!([]));
    assert_eq!(t.data("getViewState", json!({"key":key})), json!({}));
    assert_eq!(t.data("getOutlineStorage", json!({"docID":DOC})), json!({}));
    t.deny("setOutlineStorage", json!({"docID":DOC,"val":value}));
    t.deny(
        "setCriterion",
        json!({"criterion":{"name":"待读","k":"覆写"}}),
    );
    t.deny("removeCriterion", json!({"name":"待读"}));
    t.change(Change::Open);
    assert_eq!(t.data("getOutlineStorage", json!({"docID":DOC})), value);
    t.data("removeOutlineStorage", json!({"docID":DOC}));
    t.data("removeViewState", json!({"key":key}));
    t.data("removeCriterion", json!({"name":"待读"}));
    assert_eq!(t.data("getCriteria", json!({})), json!([]));
}
#[test]
fn history_content_uses_only_exact_opaque_keys() {
    let t = Test::new();
    t.store
        .edit(
            t.one,
            1,
            vec![Edit::Text {
                path: vec![0, 0],
                text: "新段落".into(),
            }],
        )
        .unwrap();
    let groups = t.data(
        "history/searchHistory",
        json!({"type":1,"query":"原有段落","notebook":BOX}),
    );
    assert_eq!(groups["totalCount"], 1);
    let stamp = &groups["histories"][0];
    let records = t.data(
        "history/getHistoryItems",
        json!({"created":stamp,"type":3,"query":DOC}),
    );
    assert_eq!(records["items"][0]["id"], DOC);
    let path = records["items"][0]["path"].as_str().unwrap();
    let body = t.data("history/getDocHistoryContent", json!({"historyPath":path}));
    assert_eq!(body["isLargeDoc"], true);
    assert!(body["content"].as_str().unwrap().contains("原有段落"));
    for bad in [
        "../../outside.sy",
        "/history/../../actual.sy",
        "/history/other/file.sy",
        "/history/x'<img>.sy",
    ] {
        t.deny("history/getDocHistoryContent", json!({"historyPath":bad}));
    }
    assert_eq!(
        t.data("history/searchHistory", json!({"query":"bogus","type":3}))["totalCount"],
        0
    );
    t.change(Change::Close);
    t.deny("history/getDocHistoryContent", json!({"historyPath":path}));
    assert_eq!(t.data("history/searchHistory", json!({}))["totalCount"], 0);
}
#[test]
fn optional_deletion_history_requires_current_matching_snapshot() {
    let t = Test::new();
    t.store.trash(t.one, 1, true).unwrap();
    let db = Connection::open(t.tmp.path().join("notes.sqlite")).unwrap();
    db.execute_batch("CREATE TABLE IF NOT EXISTS renderer_doc_bin(note INTEGER PRIMARY KEY,root,doc,book,parent,revision,created,path)").unwrap();
    assert!(db.table_exists(None, "renderer_doc_bin").unwrap());
    let path = format!("/history/deleted-0123456789abcdef0123456789abcdef-delete/{BOX}/{DOC}.sy");
    db.execute("INSERT INTO renderer_doc_bin(note,root,doc,book,parent,revision,created,path) SELECT id,id,source_id,book,parent,revision,unixepoch(),? FROM notes WHERE id=?",params![path,t.one]).unwrap();
    assert_eq!(
        t.data("history/searchHistory", json!({"op":"delete"}))["totalCount"],
        1
    );
    assert_eq!(
        t.data("history/getDocHistoryContent", json!({"historyPath":path}))["rootID"],
        DOC
    );
    db.execute("UPDATE renderer_doc_bin SET revision=revision+1", [])
        .unwrap();
    t.deny("history/getDocHistoryContent", json!({"historyPath":path}));
}
#[test]
fn profile_mismatch_and_unrelated_routes_are_not_accepted() {
    let a = Test::new();
    let b = Test::new();
    let adapter = a.config();
    assert_eq!(
        adapter
            .handle(&b.store, "/api/storage/getCriteria", &json!({}))
            .unwrap()
            .unwrap()["code"],
        -1
    );
    assert!(!a.tmp.path().join("renderer-recent.sqlite").exists());
    for path in [
        "/api/storage/setLocalStorageVal",
        "/api/storage/getInlineStyles",
        "/api/history/rollbackDocHistory",
        "/api/history/clearWorkspaceHistory",
    ] {
        assert!(adapter.handle(&a.store, path, &json!({})).is_none());
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(
            b.tmp.path().join("notes.sqlite"),
            a.tmp.path().join("renderer-recent.sqlite"),
        )
        .unwrap();
        a.deny("setCriterion", json!({"criterion":{"name":"x"}}));
    }
}
