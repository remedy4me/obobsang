use obobsang::Store;
use serde_json::{Value, json};

const INFO: &str = "/api/block/getBlockTreeInfos";
const RELEVANT: &str = "/api/block/getBlockRelevantIDs";
const BREAD: &str = "/api/block/getBlockBreadcrumb";
const CHILDREN: &str = "/api/block/getBlockBreadcrumbChildren";

fn id(n: u32) -> String {
    format!("20261027000000-{n:07}")
}
fn ids(values: &Value) -> Vec<String> {
    values
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["id"].as_str().unwrap().to_owned())
        .collect()
}
fn para(n: u32) -> Value {
    json!({"ID":id(n),"Type":"NodeParagraph","Children":[{"Type":"NodeText","Data":"A & B <C>"}]})
}
fn fixture() -> (Store, i64) {
    let mut db = Store::open(":memory:").unwrap();
    let doc = json!({"Type":"NodeDocument","ID":id(0),"Spec":"2","Properties":{"title":"样本"},"Children":[
        para(1),
        {"ID":id(2),"Type":"NodeHeading","HeadingLevel":1,"Properties":{"name":"别名 &amp; 例","fold":"1"},
            "Children":[{"Type":"NodeText","Data":"标题"}]},
        {"Type":"NodeKramdownBlockIAL","Data":format!("{{: id=\"{}\"}}",id(2))},
        {"ID":id(3),"Type":"NodeList","ListData":{"Typ":0},"Children":[
            {"ID":id(4),"Type":"NodeListItem","ListData":{"Typ":0},"Children":[para(5)]}
        ]},
        {"ID":id(6),"Type":"NodeHeading","HeadingLevel":3,"Children":[{"Type":"NodeText","Data":"三级"}]},
        para(7),
        {"ID":id(8),"Type":"NodeHeading","HeadingLevel":2},
        {"ID":id(9),"Type":"NodeHeading","HeadingLevel":1}
    ]});
    let note = db.import(1, vec![doc.to_string()]).unwrap()[0];
    (db, note)
}
fn data(db: &Store, path: &str, body: Value) -> Value {
    let mut reply = db.api(path, &body);
    assert_eq!(reply["code"], 0, "{reply}");
    reply["data"].take()
}
#[test]
fn physical_siblings_ignore_ial_and_do_not_invent_heading_parents() {
    let (db, _) = fixture();
    let all = data(
        &db,
        INFO,
        json!({"ids":[id(0),id(2),id(2),id(3),id(5),id(8),id(9),"?"]}),
    );
    assert_eq!(all.as_object().unwrap().len(), 6);
    assert_eq!(all[id(0)]["parentID"], "");
    assert_eq!(all[id(2)]["headingChildren"], true);
    assert_eq!(all[id(2)]["nextID"], id(3));
    assert_eq!(all[id(3)]["previousID"], id(2));
    assert_eq!(all[id(3)]["parentType"], "NodeDocument");
    assert_eq!(all[id(5)]["parentID"], id(4));
    assert_eq!(all[id(8)]["headingChildren"], false);
    assert_eq!(all[id(9)]["headingChildren"], false);
    assert_eq!(
        data(&db, RELEVANT, json!({"id":id(3)})),
        json!({"previousID":id(2),"nextID":id(6),"parentID":id(0)})
    );
    assert_eq!(
        data(&db, RELEVANT, json!({"id":id(5)})),
        json!({"previousID":"","nextID":"","parentID":id(4)})
    );
}

#[test]
fn heading_navigation_and_list_breadcrumbs_match_native_labels() {
    let (db, _) = fixture();
    let page = data(&db, CHILDREN, json!({"id":id(0),"offset":1,"limit":1}));
    assert_eq!(page["hasMore"], true);
    assert_eq!(
        page["items"],
        json!([{"id":id(2),"type":"NodeHeading","subType":"h1",
        "name":"别名 &amp; 例","children":null,"hasChildren":true}])
    );
    let nested = data(&db, CHILDREN, json!({"id":id(2),"offset":-2,"limit":0}));
    assert_eq!(ids(&nested["items"]), [id(3), id(6), id(8)]);
    assert_eq!(nested["items"][0]["name"], "A &amp; B &lt;C&gt;");
    assert_eq!(nested["items"][0]["subType"], "u");
    assert_eq!(nested["items"][1]["hasChildren"], true);
    assert!(nested["items"][2].get("hasChildren").is_none());
    let list = data(&db, BREAD, json!({"id":id(5)}));
    assert_eq!(ids(&list), [id(0), id(2), id(4)]);
    assert_eq!(list[1]["name"], "标题");
    assert_eq!(list[2]["name"], "A &amp; B &lt;C&gt;");
    let path = data(&db, BREAD, json!({"id":id(7),"excludeTypes":["NodeText"]}));
    assert_eq!(ids(&path), [id(0), id(2), id(6), id(7)]);
    for i in 1..=3 {
        assert_eq!(path[i]["name"], "");
    }
    assert_eq!(
        data(&db, CHILDREN, json!({"id":id(0),"offset":256})),
        json!({"items":[],"hasMore":false})
    );
}

#[test]
fn pagination_bound_and_malformed_or_missing_ids() {
    let (mut db, note) = fixture();
    let doc = json!({"Type":"NodeDocument","Spec":"2","ID":id(10),"Properties":{"title":"长文"},
        "Children":(11..311).map(para).collect::<Vec<_>>()});
    db.import(1, vec![doc.to_string()]).unwrap();
    for (limit, len) in [(0, 64), (999, 256)] {
        let page = data(&db, CHILDREN, json!({"id":id(10),"limit":limit}));
        assert_eq!(page["items"].as_array().unwrap().len(), len);
        assert_eq!(page["hasMore"], true);
    }
    assert_eq!(data(&db, BREAD, json!({"id":"?"})), json!([]));
    assert_eq!(
        db.api(RELEVANT, &json!({"id":"?"}))["data"],
        json!({"closeTimeout":7000})
    );
    for (path, body) in [
        (INFO, json!({"ids":[id(1),id(9999)]})),
        (INFO, json!({"ids":[id(1),null]})),
        (INFO, json!({"ids":vec![id(1);501]})),
        (CHILDREN, json!({"id":"?"})),
        (BREAD, json!({"id":id(1),"excludeTypes":[{}]})),
        (CHILDREN, json!({"id":id(1),"limit":"1"})),
    ] {
        assert_eq!(db.api(path, &body)["code"], -1);
    }
    db.trash(note, 1, true).unwrap();
    for path in [BREAD, CHILDREN, RELEVANT] {
        assert_eq!(db.api(path, &json!({"id":id(1)}))["msg"], "block not found");
    }
    assert_eq!(db.api(INFO, &json!({"ids":[id(10),id(1)]}))["code"], -1);
}

#[test]
fn recent_updates_rank_paragraphs_by_block_time_and_redact_private_memos() {
    let dir = tempfile::tempdir().unwrap();
    let book = id(100);
    let root = dir.path().join(&book);
    std::fs::create_dir_all(root.join(".siyuan")).unwrap();
    std::fs::write(root.join(".siyuan/conf.json"), r#"{"name":"最近"}"#).unwrap();
    let mut children = vec![json!({"Type":"NodeHeading","ID":id(1),"HeadingLevel":1})];
    for i in 2..=21 {
        let mut p = para(i);
        p["Properties"] =
            json!({"id":id(i),"updated":format!("202610270000{i:02}"),"memo":"私密信息"});
        if i == 21 {
            p["Children"] = json!([{"Type":"NodeText","Data":"字"}]);
        }
        if i == 20 {
            p["Children"] = json!([
                {"Type":"NodeTextMark","TextMarkType":"inline-memo","TextMarkTextContent":"显示","TextMarkInlineMemoContent":"私密信息"},
                {"Type":"NodeTextMark","TextMarkType":"tag","TextMarkTextContent":"A &amp; B"}]);
        }
        if i == 19 {
            p["Children"][0]["Data"] = json!("字".repeat(5200));
        }
        children.push(p);
    }
    let doc = json!({"ID":id(0),"Type":"NodeDocument","Spec":"2",
        "Properties":{"id":id(0),"title":"A &amp; B"},"Children":children});
    std::fs::write(root.join(format!("{}.sy", id(0))), doc.to_string()).unwrap();
    let mut db = Store::open(":memory:").unwrap();
    let report = db.import_workspace(dir.path()).unwrap();
    let endpoint = "/api/block/getRecentUpdatedBlocks";
    let rows = data(&db, endpoint, json!({}));
    assert_eq!(ids(&rows), (5..=20).rev().map(id).collect::<Vec<_>>());
    assert_eq!(rows[0]["content"], "显示#A &amp; B#");
    assert_eq!(rows[0]["tag"], "#A &amp; B#");
    assert_eq!(rows[0]["hPath"], "/A &amp; B");
    assert_eq!(rows[0]["parentID"], id(1));
    assert_eq!(rows[0]["sort"], 10);
    assert_eq!(rows[0]["memo"], "");
    assert_eq!(rows[0]["markdown"], "");
    assert!(rows[0]["ial"].get("memo").is_none());
    assert!(!rows.to_string().contains("私密信息"));
    assert_eq!(rows[1]["content"], format!("{}...", "字".repeat(5120)));
    db.trash(db.tree(report.books[0]).unwrap()[0].id, 1, true)
        .unwrap();
    assert_eq!(data(&db, endpoint, json!({})), json!([]));
}
