use obobsang::{
    Error, Store,
    av::{ViewAction as Action, ViewChange, ViewContext, ViewPlan},
    book_state::Change,
};
use serde_json::{Value, json};
use std::fs;

const AV: &str = "storage/av/demo.json";
const TABLE: &str = "vtable";
const CARDS: &str = "vcards";

fn source() -> Value {
    json!({"id":"demo","name":"阅读","spec":8,"extra":{"version":3},
    "keyValues":[
        {"key":{"id":"key","type":"block","name":"书名"},"values":[{"id":"c","blockID":"r","keyID":"key","type":"block","block":{"content":"三体"},"isDetached":true}]},
        {"key":{"id":"tags","type":"select","name":"分类","options":[{"name":"科幻","color":"3"}]}},
        {"key":{"id":"calc","type":"template","name":"说明","template":".action{.书名}"}}
    ],"views":[
        {"id":TABLE,"type":"table","name":"书目","icon":"📖","desc":"保持","itemIds":["r"],
            "table":{"id":"t","columns":[{"id":"key","width":"230px","wrap":true},{"id":"tags","hidden":true},{"id":"calc"}]},
            "list":{"id":"temp","columns":[{"id":"key"}]},"extension":{"k":12},
            "filters":[{"column":"","operator":"","value":null,"combination":"and"}],
            "sorts":[{"column":"key","order":"ASC"}]},
        {"id":CARDS,"type":"gallery","name":"封面","gallery":{"id":"g","fields":[{"id":"key"}],"cardWidth":210}}
    ]})
}
fn node(id: &str, view: &str) -> Value {
    json!({"ID":id,"Type":"NodeAttributeView","AttributeViewID":"demo","AttributeViewType":if view==TABLE{"table"}else{"gallery"},
        "Properties":{"id":id,"custom-sy-av-view":view,"custom-keep":"保留"}})
}
struct Fixture {
    root: tempfile::TempDir,
    db: Store,
    first: i64,
    second: i64,
    book: i64,
    other: i64,
    file: i64,
}
impl Fixture {
    fn new(doc: Value, second: Value, dep: Option<Value>) -> Self {
        let root = tempfile::tempdir().unwrap();
        let input = root.path().join("input");
        fs::create_dir_all(input.join("storage/av")).unwrap();
        fs::write(input.join(AV), doc.to_string()).unwrap();
        if let Some(other) = dep {
            fs::write(input.join("storage/av/other.json"), other.to_string()).unwrap();
        }
        for (dir, children) in [
            ("a", json!([node("b1", TABLE), node("b2", CARDS)])),
            ("b", json!([second])),
        ] {
            let book = input.join(dir);
            fs::create_dir_all(book.join(".siyuan")).unwrap();
            fs::write(
                book.join(".siyuan/conf.json"),
                json!({"name":dir}).to_string(),
            )
            .unwrap();
            let id = format!("doc{dir}");
            fs::write(
                book.join(format!("{id}.sy")),
                json!({"ID":id,"Type":"NodeDocument","Spec":"2",
                "Properties":{"id":id,"title":dir},"Children":children})
                .to_string(),
            )
            .unwrap();
        }
        let mut db = Store::open(root.path().join("local.db")).unwrap();
        let report = db.import_workspace(&input).unwrap();
        let book = report.books[0];
        let other = report.books[1];
        let first = db.tree(book).unwrap()[0].id;
        let second = db.tree(other).unwrap()[0].id;
        let file = db
            .resources(book)
            .unwrap()
            .iter()
            .find(|r| r.path == AV)
            .unwrap()
            .id;
        Self {
            root,
            db,
            first,
            second,
            book,
            other,
            file,
        }
    }
    fn basic() -> Self {
        Self::new(source(), node("b3", TABLE), None)
    }
    fn request(&self, view: &str, revision: i64, action: Action) -> ViewChange {
        ViewChange {
            view: view.into(),
            action,
            context: Some(ViewContext {
                note: self.first,
                revision,
                block: "b1".into(),
            }),
        }
    }
    fn apply(&self, revision: i64, request: ViewChange) -> ViewPlan {
        let p = self
            .db
            .preview_view_change(self.file, revision, request.clone())
            .unwrap();
        self.db
            .apply_view_change(self.file, revision, request, p.token)
            .unwrap()
    }
    fn av(&self, original: bool) -> Value {
        let tmp = tempfile::tempdir().unwrap();
        let out = tmp.path().join("out");
        if original {
            self.db.export_snapshot(self.book, &out)
        } else {
            self.db.export_current(self.book, &out)
        }
        .unwrap();
        serde_json::from_slice(&fs::read(out.join(AV)).unwrap()).unwrap()
    }
}
fn duplicate() -> Action {
    Action::Duplicate {
        name: "副本".into(),
    }
}

#[test]
fn copy_updates_each_mirror_once_and_keeps_all_underlying_data() {
    let f = Fixture::basic();
    let req = f.request(TABLE, 1, duplicate());
    let plan = f.db.preview_view_change(f.file, 1, req.clone()).unwrap();
    assert_eq!(plan.rows, 1);
    assert_eq!(plan.mirrors, 3);
    assert_eq!(plan.impacts.len(), 2);
    assert_eq!(plan.impacts[0].blocks, 2);
    assert_eq!(f.av(false), source());
    assert!(f.db.history(f.first).unwrap().is_empty());
    let result =
        f.db.apply_view_change(f.file, 1, req.clone(), plan.token)
            .unwrap();
    assert!(matches!(
        f.db.apply_view_change(f.file, 1, req, plan.token),
        Err(Error::Conflict)
    ));
    let copy = &result.next;
    let av = f.av(false);
    let item = &av["views"][2];
    assert_eq!(item["id"], *copy);
    assert_eq!(item["name"], "副本");
    for kind in ["table", "list"] {
        assert_ne!(item[kind]["id"], source()["views"][0][kind]["id"]);
        assert_eq!(item[kind]["columns"], source()["views"][0][kind]["columns"]);
    }
    for k in ["filters", "sorts", "extension", "desc", "icon", "itemIds"] {
        assert_eq!(item[k], source()["views"][0][k]);
    }
    assert_eq!(av["keyValues"], source()["keyValues"]);
    assert_eq!(
        f.db.table_view(f.file, copy).unwrap().rows[0].cells[1].text,
        "三体"
    );
    for (id, block, desired) in [
        (f.first, "b1", copy.as_str()),
        (f.first, "b2", CARDS),
        (f.second, "b3", TABLE),
    ] {
        let view = f.db.database_view(id, 2, block).unwrap();
        assert_eq!(view.view, desired);
        assert_eq!(view.visible.unwrap().contains(copy), block == "b1");
        assert_eq!(f.db.history(id).unwrap().len(), 1);
    }
    assert_eq!(f.av(true), source());
    let result = f.apply(2, f.request(copy, 2, Action::Delete));
    assert_eq!(result.next, TABLE);
    assert_eq!(result.impacts.len(), 1);
    assert_eq!(f.av(false), source());
    assert_eq!(f.av(true), source());
    assert_eq!(f.db.database_view(f.first, 3, "b1").unwrap().view, TABLE);
    assert_eq!(
        f.db.document(f.first, 3).unwrap()["Children"][0]["Properties"]["custom-keep"],
        "保留"
    );
}

#[test]
fn deletion_follows_global_order_and_restricted_visibility() {
    let mut other = node("b3", TABLE);
    other["Properties"]["custom-sy-av-visible-views"] = json!(" vtable, vtable");
    let f = Fixture::new(source(), other, None);
    f.apply(1, f.request(CARDS, 1, Action::Move { after: None }));
    assert_eq!(f.db.table(f.file).unwrap().view_order, [CARDS, TABLE]);
    f.apply(
        2,
        f.request(
            CARDS,
            1,
            Action::Rename {
                name: "画廊".into(),
            },
        ),
    );
    assert_eq!(
        f.db.gallery_view(f.file, CARDS).unwrap().galleries[0].name,
        "画廊"
    );
    assert!(f.db.history(f.first).unwrap().is_empty());
    let r = f.apply(3, f.request(TABLE, 1, Action::Delete));
    assert_eq!(r.next, CARDS);
    assert_eq!(r.next_layout, "gallery");
    assert_eq!(
        f.db.database_view(f.second, 2, "b3")
            .unwrap()
            .visible
            .unwrap(),
        [CARDS]
    );
    assert_eq!(
        f.db.document(f.first, 2).unwrap()["Children"][0]["AttributeViewType"],
        "gallery"
    );
    assert!(
        f.db.preview_view_change(f.file, 4, f.request(CARDS, 2, Action::Delete))
            .is_err()
    );
    assert_eq!(f.av(false)["keyValues"], source()["keyValues"]);
}
#[test]
fn changed_mirrors_tampered_plan_and_late_write_failure_never_partially_commit() {
    let f = Fixture::basic();
    let req = f.request(TABLE, 1, Action::Delete);
    let plan = f.db.preview_view_change(f.file, 1, req.clone()).unwrap();
    assert!(matches!(
        f.db.apply_view_change(f.file, 1, f.request(TABLE, 1, duplicate()), plan.token),
        Err(Error::Conflict)
    ));
    let second = Store::open(f.root.path().join("local.db")).unwrap();
    second
        .set_database_view(f.second, 1, "b3", f.file, 1, CARDS)
        .unwrap();
    assert!(matches!(
        f.db.apply_view_change(f.file, 1, req.clone(), plan.token),
        Err(Error::Conflict)
    ));
    assert!(f.db.history(f.first).unwrap().is_empty());
    let preview = f.db.preview_view_change(f.file, 1, req.clone()).unwrap();
    let sql = rusqlite::Connection::open(f.root.path().join("local.db")).unwrap();
    sql.execute_batch("CREATE TRIGGER refuse_av BEFORE UPDATE ON resources BEGIN SELECT RAISE(ABORT,'injected'); END").unwrap();
    assert!(
        f.db.apply_view_change(f.file, 1, req, preview.token)
            .is_err()
    );
    assert_eq!(f.av(false), source());
    assert_eq!(f.db.get(f.first).unwrap().revision, 1);
    assert!(f.db.history(f.first).unwrap().is_empty());
}
#[test]
fn closed_and_trashed_notes_and_external_detail_views_are_protected() {
    let f = Fixture::basic();
    f.db.change_book(f.other, &f.db.book_catalog().unwrap().stamp, Change::Close)
        .unwrap();
    assert!(
        f.db.preview_view_change(f.file, 1, f.request(TABLE, 1, Action::Delete))
            .is_err()
    );
    assert!(
        f.db.preview_view_change(f.file, 1, f.request(TABLE, 1, duplicate()))
            .is_err()
    );
    f.db.change_book(f.other, &f.db.book_catalog().unwrap().stamp, Change::Open)
        .unwrap();
    f.db.trash(f.second, 1, true).unwrap();
    assert!(
        f.db.preview_view_change(f.file, 1, f.request(TABLE, 1, Action::Delete))
            .is_err()
    );
    assert_eq!(f.av(false), source());
    let dep = json!({"id":"other","keyValues":[{"key":{"type":"relation","relation":{"avID":"demo","detailView":{"spec":1,"viewID":TABLE}}}}]});
    let f = Fixture::new(source(), node("b3", TABLE), Some(dep));
    assert!(
        f.db.preview_view_change(f.file, 1, f.request(TABLE, 1, Action::Delete))
            .is_err()
    );
    f.apply(1, f.request(CARDS, 1, Action::Delete));
    assert_eq!(f.av(false)["views"][0]["id"], TABLE);
}
#[test]
fn grouped_copies_get_fresh_group_and_layout_ids() {
    let f = Fixture::basic();
    f.db.set_table_group(f.file, 1, TABLE, Some("tags"), false)
        .unwrap();
    let before = f.av(false);
    let result = f.apply(
        2,
        ViewChange {
            view: TABLE.into(),
            action: duplicate(),
            context: None,
        },
    );
    assert!(result.impacts.is_empty());
    let after = f.av(false);
    let copy = &after["views"][2];
    assert_eq!(after["views"][0], before["views"][0]);
    let original = before["views"][0]["groups"].as_array().unwrap();
    assert!(!original.is_empty());
    for (i, g) in original.iter().enumerate() {
        let cloned = &copy["groups"][i];
        assert_ne!(g["id"], cloned["id"]);
        assert_ne!(g["table"]["id"], cloned["table"]["id"]);
        assert_eq!(g["groupVal"], cloned["groupVal"]);
        assert_eq!(g["groupItemIds"], cloned["groupItemIds"]);
    }
}

#[test]
fn resource_copy_preserves_implicit_block_visibility_and_rejects_ambiguous_config() {
    let f = Fixture::basic();
    let mut req = f.request(TABLE, 1, duplicate());
    req.context = None;
    let result = f.apply(1, req.clone());
    assert_eq!(result.mirrors, 3);
    assert!(result.impacts.is_empty() && result.mapping.is_none());
    assert_eq!(f.av(false)["views"][2]["id"], result.next);
    let mapping = f.db.database_view(f.first, 1, "b1").unwrap();
    assert!(mapping.visible.is_none());
    assert_eq!(mapping.view, TABLE);
    for id in [f.first, f.second] {
        assert!(f.db.history(id).unwrap().is_empty());
    }
    for malformed in [json!({"id":"bad"}), json!([{"id":"grp","groups":true}])] {
        let mut doc = source();
        doc["views"][0]["groups"] = malformed;
        let f = Fixture::new(doc.clone(), node("b3", TABLE), None);
        assert!(f.db.preview_view_change(f.file, 1, req.clone()).is_err());
        assert_eq!(f.av(false), doc);
    }
}
