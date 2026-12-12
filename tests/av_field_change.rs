use obobsang::{
    Error, Store,
    av::{FieldChange, FieldPlan},
};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::fs;
use tempfile::{TempDir, tempdir};

fn selection(contents: &[&str]) -> Value {
    json!({"type":"mSelect","mSelect":contents.iter().map(|name|json!({"content":name,"color":if *name=="old"{"2"}else{"3"}})).collect::<Vec<_>>()})
}
fn rule() -> Value {
    json!({"column":"tag","operator":"Contains","value":selection(&["old"]),"keep":1})
}
fn primary() -> Value {
    json!({"key":{"id":"pk","name":"标题","type":"block"},"values":[
        {"id":"c1","keyID":"pk","type":"block","blockID":"r1","block":{"content":"甲"}},
        {"id":"c2","keyID":"pk","type":"block","blockID":"r2","block":{"content":"乙"}}]})
}
fn source() -> Value {
    json!({"id":"books","name":"书目","spec":8,"keep":{"value":2},"keyIDs":["tag","cost","pk"],"keyValues":[
        primary(),
        {"key":{"id":"tag","name":"标签","type":"mSelect","options":[
            {"name":"old","color":"2","desc":"old info"},{"name":"other","color":"3"},
            {"name":"new","color":"3","desc":"target info","keep":1}]},
         "values":[
            {"type":"mSelect","id":"cell1","keyID":"tag","blockID":"r1","createdAt":1,
             "mSelect":[{"content":"old","color":"2"},{"content":"other","color":"3"},{"content":"new","color":"3","keep":1}]},
            {"type":"mSelect","id":"cell2","keyID":"tag","blockID":"r2",
             "mSelect":[{"content":"old","color":"2","keep":2,"resolvedColor":"stale"}]}]},
        {"key":{"id":"cost","name":"金额","type":"number"},
         "values":[{"type":"number","id":"price1","keyID":"cost","blockID":"r1","number":{"content":5,"isNotEmpty":true}}]}],
        "newItemTemplates":[{"id":"d","name":"默认","fieldValues":{"tag":{"mode":"static","value":selection(&["old","other","new"])},"cost":{"mode":"static","value":{"type":"number","number":{"content":1}}}}}],
        "views":[{"id":"tv","type":"table","name":"清单","table":{"columns":[{"id":"pk","width":"190px"},{"id":"tag"},{"id":"cost","hidden":true}]},
            "itemIds":["r2","r1"],"sorts":[{"column":"cost","order":"ASC"}],
            "filters":[{"combination":"and","filters":[rule(),{"combination":"or","filters":[{"column":"cost","operator":">","value":{"type":"number","number":{"content":1}}}]}]}],
            "conditionalColors":[{"filter":rule()}]},
           {"id":"gv","type":"gallery","name":"卡片","gallery":{"fields":[{"id":"cost"},{"id":"pk","fullRow":true}]}}]})
}
fn peer() -> Value {
    json!({"id":"people","name":"作者","spec":8,"keyValues":[primary(),
        {"key":{"id":"link","name":"书","type":"relation","relation":{"avID":"books","candidateFilters":[rule()]}}},
        {"key":{"id":"count","name":"数量","type":"rollup","rollup":{"keyID":"pk","relationKeyID":"link","filters":[rule()],"calc":{"operator":"Count all"}}}}],
        "views":[{"id":"pv","type":"table","table":{"columns":[{"id":"pk"},{"id":"link"}]}}]})
}
struct Fixture {
    db: Store,
    sql: Connection,
    _dir: TempDir,
    id: i64,
    book: i64,
}
impl Fixture {
    fn new(doc: Value, other: Value) -> Self {
        let dir = tempdir().unwrap();
        let data = dir.path().join("input");
        fs::create_dir_all(data.join("book/.siyuan")).unwrap();
        fs::write(data.join("book/.siyuan/conf.json"), r#"{"name":"测试"}"#).unwrap();
        fs::create_dir_all(data.join("storage/av")).unwrap();
        fs::write(data.join("storage/av/books.json"), doc.to_string()).unwrap();
        fs::write(data.join("storage/av/people.json"), other.to_string()).unwrap();
        let path = dir.path().join("local.db");
        let mut db = Store::open(&path).unwrap();
        let book = db.import_workspace(&data).unwrap().books[0];
        let id = db
            .resources(book)
            .unwrap()
            .into_iter()
            .find(|r| r.path.ends_with("/books.json"))
            .unwrap()
            .id;
        Self {
            db,
            sql: Connection::open(path).unwrap(),
            _dir: dir,
            id,
            book,
        }
    }
    fn stored(&self, name: &str) -> (i64, Value) {
        let (r, b): (i64, Vec<u8>) = self
            .sql
            .query_row(
                "SELECT revision,coalesce(edited,data) FROM resources WHERE path=?",
                [format!("storage/av/{name}.json")],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        (r, serde_json::from_slice(&b).unwrap())
    }
    fn preview(&self, req: &FieldChange) -> FieldPlan {
        self.db
            .preview_field_change(self.id, 1, req.clone())
            .unwrap()
    }
    fn apply(&self, req: FieldChange) -> FieldPlan {
        let plan = self.preview(&req);
        assert!(plan.blockers.is_empty(), "{plan:?}");
        self.db
            .apply_field_change(self.id, 1, req, plan.token.unwrap())
            .unwrap()
    }
}
fn merge(remove_old: bool) -> FieldChange {
    FieldChange::Merge {
        field: "tag".into(),
        old: "old".into(),
        into: "new".into(),
        remove_old,
    }
}
fn delete(field: &str) -> FieldChange {
    FieldChange::Delete {
        field: field.into(),
    }
}

#[test]
fn native_merge_preserves_target_definition_metadata_and_distinct_order_rules() {
    for remove in [false, true] {
        let f = Fixture::new(source(), peer());
        let request = merge(remove);
        let p = f.preview(&request);
        assert_eq!(
            (p.cells, p.duplicates, p.options),
            (2, 1, usize::from(remove))
        );
        assert_eq!(f.stored("books"), (1, source()));
        assert_eq!(f.stored("people"), (1, peer()));
        f.apply(request);
        let (v, doc) = f.stored("books");
        assert_eq!(v, 2);
        let mut expected = source();
        let c = &mut expected["keyValues"][1];
        if remove {
            c["key"]["options"].as_array_mut().unwrap().remove(0);
        }
        c["values"][0]["mSelect"].as_array_mut().unwrap().remove(0);
        c["values"][1]["mSelect"] = json!([{"content":"new","color":"3","keep":2}]);
        expected["newItemTemplates"][0]["fieldValues"]["tag"]["value"] =
            selection(&["new", "other"]);
        expected["views"][0]["filters"][0]["filters"][0]["value"] = selection(&["new"]);
        expected["views"][0]["conditionalColors"][0]["filter"]["value"] = selection(&["new"]);
        assert_eq!(doc, expected);
        let mut other = peer();
        other["keyValues"][1]["key"]["relation"]["candidateFilters"][0]["value"] =
            selection(&["new"]);
        other["keyValues"][2]["key"]["rollup"]["filters"][0]["value"] = selection(&["new"]);
        assert_eq!(f.stored("people"), (2, other));
        let snapshot = f._dir.path().join("original");
        f.db.export_snapshot(f.book, &snapshot).unwrap();
        assert_eq!(
            fs::read_to_string(snapshot.join("storage/av/books.json")).unwrap(),
            source().to_string()
        );
    }
}
#[test]
fn deleting_a_hidden_column_only_removes_its_settings_and_values() {
    let f = Fixture::new(source(), peer());
    let plan = f.apply(delete("cost"));
    assert_eq!((plan.cells, plan.rows, plan.impacts.len()), (1, 2, 3));
    let mut expected = source();
    expected["keyIDs"] = json!(["tag", "pk"]);
    expected["keyValues"].as_array_mut().unwrap().pop();
    expected["views"][0]["table"]["columns"]
        .as_array_mut()
        .unwrap()
        .pop();
    expected["views"][0]
        .as_object_mut()
        .unwrap()
        .remove("sorts");
    expected["views"][0]["filters"][0]["filters"] = json!([rule()]);
    expected["views"][1]["gallery"]["fields"]
        .as_array_mut()
        .unwrap()
        .remove(0);
    expected["newItemTemplates"][0]["fieldValues"]
        .as_object_mut()
        .unwrap()
        .remove("cost");
    assert_eq!(f.stored("books"), (2, expected));
    assert_eq!(f.stored("people"), (1, peer()));
}
#[test]
fn protected_and_dependent_columns_cannot_be_removed_by_forging_a_token() {
    let f = Fixture::new(source(), peer());
    for id in ["pk", "tag"] {
        let req = delete(id);
        let plan = f.preview(&req);
        assert!(plan.token.is_none() && !plan.blockers.is_empty());
        assert!(f.db.apply_field_change(f.id, 1, req, [0; 32]).is_err());
    }
    assert_eq!(f.stored("books"), (1, source()));
    for formula in [
        ".action{.金额}",
        ".action{index .id_mod \"cost\"}",
        ".action{unknownCall}",
    ] {
        let mut doc = source();
        doc["keyValues"][0]["key"]["renderTemplate"] = json!(formula);
        let f = Fixture::new(doc, peer());
        assert!(f.preview(&delete("cost")).token.is_none());
    }
    let mut other = peer();
    other["keyValues"][2]["key"]["rollup"]["keyID"] = json!("cost");
    let f = Fixture::new(source(), other);
    assert!(
        f.preview(&delete("cost"))
            .blockers
            .iter()
            .any(|b| b.contains("作者"))
    );
}
#[test]
fn stale_target_or_modified_request_and_rollback_after_peer_write() {
    let f = Fixture::new(source(), peer());
    let req = merge(false);
    let token = f.preview(&req).token.unwrap();
    assert!(matches!(
        f.db.apply_field_change(f.id, 1, merge(true), token),
        Err(Error::Conflict)
    ));
    f.sql
        .execute(
            "UPDATE resources SET revision=revision+1 WHERE path='storage/av/people.json'",
            [],
        )
        .unwrap();
    assert!(matches!(
        f.db.apply_field_change(f.id, 1, req.clone(), token),
        Err(Error::Conflict)
    ));
    let token = f.preview(&req).token.unwrap();
    f.sql.execute_batch("CREATE TRIGGER reject_source BEFORE UPDATE ON resources WHEN OLD.path='storage/av/books.json' BEGIN SELECT RAISE(ABORT,'test'); END;").unwrap();
    assert!(f.db.apply_field_change(f.id, 1, req, token).is_err());
    assert_eq!(f.stored("books"), (1, source()));
    assert_eq!(f.stored("people"), (2, peer()));
}
#[test]
fn invalid_relations_and_metadata_loss_and_unknown_endpoints_fail_closed() {
    for key in ["isTwoWay", "tree", "rule"] {
        let mut other = peer();
        match key {
            "tree" => other["subItems"] = json!({"enabled":true}),
            "rule" => other["automations"] = json!({"rules":[{"enabled":true}]}),
            _ => other["keyValues"][1]["key"]["relation"]["isTwoWay"] = json!(true),
        }
        let f = Fixture::new(source(), other.clone());
        assert!(f.db.preview_field_change(f.id, 1, merge(false)).is_err());
        assert_eq!(f.stored("people"), (1, other));
    }
    let mut malformed = source();
    malformed["keyValues"][1]["values"][0]["mSelect"][0]["unknown"] = json!(true);
    let f = Fixture::new(malformed, peer());
    assert!(f.db.preview_field_change(f.id, 1, merge(false)).is_err());
    let f = Fixture::new(source(), peer());
    for into in ["missing", "old"] {
        assert!(
            f.db.preview_field_change(
                f.id,
                1,
                FieldChange::Merge {
                    field: "tag".into(),
                    old: "old".into(),
                    into: into.into(),
                    remove_old: true
                }
            )
            .is_err()
        );
    }
}
fn convert(field: &str, into: &str) -> FieldChange {
    FieldChange::Convert {
        field: field.into(),
        into: into.into(),
    }
}

#[test]
fn conversion_is_lossless_or_blocked_across_all_views() {
    let mut source = source();
    source["keyValues"].as_array_mut().unwrap().push(json!({
        "key":{"id":"blank","type":"text","name":"空列","desc":"保留","template":""},"values":[]
    }));
    source["views"][0]["table"]["columns"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id":"blank","width":"198px","hidden":true}));
    let f = Fixture::new(source.clone(), peer());
    assert!(f.preview(&convert("cost", "text")).token.is_none());
    assert!(f.preview(&convert("tag", "select")).token.is_none());
    assert!(
        f.db.preview_field_change(f.id, 1, convert("pk", "url"))
            .is_err()
    );
    assert!(
        f.db.preview_field_change(f.id, 1, convert("blank", "relation"))
            .is_err()
    );
    f.apply(convert("blank", "number"));
    source["keyValues"][3]["key"]["type"] = json!("number");
    assert_eq!(f.stored("books"), (2, source.clone()));
    source["keyValues"][3] = json!({"key":{"id":"blank","name":"单选","type":"select","options":[{"name":"old","color":"2","desc":"说明"}]},
    "values":[{"id":"choice","keyID":"blank","type":"select","blockID":"r2","mSelect":[{"content":"old","color":"2"}]}]});
    let f = Fixture::new(source.clone(), peer());
    let req = convert("blank", "mSelect");
    let plan = f.apply(req);
    assert_eq!((plan.cells, plan.options), (1, 1));
    source["keyValues"][3]["key"]["type"] = json!("mSelect");
    source["keyValues"][3]["values"][0]["type"] = json!("mSelect");
    assert_eq!(f.stored("books"), (2, source.clone()));
    let req = convert("blank", "select");
    let token =
        f.db.preview_field_change(f.id, 2, req.clone())
            .unwrap()
            .token
            .unwrap();
    f.db.apply_field_change(f.id, 2, req, token).unwrap();
    assert_eq!(
        f.stored("books").1["keyValues"][3]["values"][0]["type"],
        "select"
    );
    source["views"][0]["table"]["columns"][3]["calc"] = json!({"operator":"Count all"});
    let f = Fixture::new(source.clone(), peer());
    assert!(f.preview(&convert("blank", "select")).token.is_none());
    source["views"][0]["table"]["columns"][3]
        .as_object_mut()
        .unwrap()
        .remove("calc");
    source["keyValues"][3]["key"]["options"]
        .as_array_mut()
        .unwrap()
        .push(json!({"name":"new","color":"3"}));
    source["keyValues"][3]["values"][0]["mSelect"] = selection(&["old", "new"])["mSelect"].clone();
    let f = Fixture::new(source.clone(), peer());
    assert!(
        f.preview(&convert("blank", "select"))
            .blockers
            .iter()
            .any(|b| b.contains("多个"))
    );
    assert_eq!(f.stored("books"), (1, source));
}

#[test]
fn ambiguous_selections_and_case_aliases_do_not_become_lossy_merges() {
    for path in [
        "/keyValues/1/values/0",
        "/keyValues/1/key/options/0",
        "/views/0/conditionalColors/0/filter/value",
        "/newItemTemplates/0/fieldValues/tag",
    ] {
        let mut doc = source();
        let alias = if path.contains("options") {
            "Name"
        } else if path.contains("Templates") {
            "Value"
        } else {
            "MSelect"
        };
        doc.pointer_mut(path).unwrap()[alias] = json!([]);
        let f = Fixture::new(doc.clone(), peer());
        assert!(
            f.db.preview_field_change(f.id, 1, merge(true)).is_err(),
            "{path}"
        );
        assert_eq!(f.stored("books"), (1, doc));
    }
    let mut doc = source();
    doc["views"][0]["conditionalColors"][0]["filter"]["value"] = selection(&["old", "new"]);
    let f = Fixture::new(doc.clone(), peer());
    assert!(f.db.preview_field_change(f.id, 1, merge(false)).is_err());
    assert_eq!(f.stored("books"), (1, doc));
}
