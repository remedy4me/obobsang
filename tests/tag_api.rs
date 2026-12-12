use obobsang::Store;
use serde_json::{Value, json};

const API: &str = "/api/tag/getTag";
const DOC: &str = "20261130000001-doc0001";
const BLOCK: &str = "20261130000002-para001";

fn source(tags: &str, body: &[&str]) -> Value {
    let mut children = vec![json!({"Type":"NodeText","Data":"#ordinary text#"})];
    for tag in body {
        children.push(
            json!({"Type":"NodeTextMark","TextMarkType":"tag strong","TextMarkTextContent":tag}),
        );
    }
    json!({"ID":DOC,"Type":"NodeDocument","Spec":"2","Properties":{"title":"tags","id":DOC,"tags":tags},
        "Children":[{"ID":BLOCK,"Type":"NodeParagraph","Properties":{"id":BLOCK},"Children":children}]})
}

fn populated(value: Value) -> Store {
    let mut db = Store::open(":memory:").unwrap();
    db.import(1, vec![value.to_string()]).unwrap();
    db
}

fn get(db: &Store, body: Value) -> Value {
    let result = db.api(API, &body);
    assert_eq!(result["code"], 0, "{result}");
    result["data"].clone()
}
fn names(tags: &Value) -> Vec<&str> {
    tags.as_array()
        .unwrap()
        .iter()
        .map(|tag| tag["name"].as_str().unwrap())
        .collect()
}

#[test]
fn active_tag_tree_includes_prefixes_but_counts_only_direct_occurrences() {
    let tmp = tempfile::tempdir().unwrap();
    let profile = tmp.path().join("notes.sqlite");
    let mut store = Store::open(&profile).unwrap();
    let raw = source(
        "Plan,Plan/Day2,Planner",
        &["Plan", "Plan", "Plan/Day2/Deep", "AT&amp;T/&lt;Demo&gt;"],
    )
    .to_string();
    let id = store.import(1, vec![raw.clone()]).unwrap()[0];
    let db = Store::read_only(&profile).unwrap();
    assert_eq!(
        get(&db, json!({})),
        json!([
            {"name":"AT&T","label":"AT&amp;T","type":"tag","depth":0,"count":0,"children":[
                {"name":"<Demo>","label":"AT&amp;T/&lt;Demo&gt;","type":"tag","depth":1,"count":1,"children":null}]},
            {"name":"Plan","label":"Plan","type":"tag","depth":0,"count":3,"children":[
                {"name":"Day2","label":"Plan/Day2","type":"tag","depth":1,"count":1,"children":[
                    {"name":"Deep","label":"Plan/Day2/Deep","type":"tag","depth":2,"count":1,"children":null}]}]},
            {"name":"Planner","label":"Planner","type":"tag","depth":0,"count":1,"children":null}
        ])
    );
    let by_count = get(&db, json!({"sort":8}));
    assert_eq!(names(&by_count), ["Plan", "Planner", "AT&T"]);
    assert_eq!(
        names(&get(&db, json!({"sort":7}))),
        ["AT&T", "Planner", "Plan"]
    );
    assert_eq!(store.original(id).unwrap(), raw);
    assert_eq!(store.get(id).unwrap().revision, 1);
    assert!(store.history(id).unwrap().is_empty());
    store.trash(id, 1, true).unwrap();
    assert_eq!(get(&db, json!({})), json!([]));
    store.trash(id, 2, false).unwrap();
    assert_eq!(get(&db, json!({"sort":8})), by_count);
}

#[test]
fn default_gb18030_name_order_and_numeric_sort_apply_at_each_depth() {
    let db = populated(source("张,李,Plan/Day2,Plan/Day10,Plan/Day1,a,Book", &[]));
    let tags = get(
        &db,
        json!({"sort":null,"app":null,"ignoreMaxListHint":null}),
    );
    assert_eq!(names(&tags), ["a", "Book", "Plan", "李", "张"]);
    assert_eq!(names(&tags[2]["children"]), ["Day1", "Day10", "Day2"]);
    let desc = get(&db, json!({"sort":1}));
    assert_eq!(names(&desc), ["张", "李", "Plan", "Book", "a"]);
    for sort in [4.0, 4.8, 6.0, 999.0] {
        let sorted = get(
            &db,
            json!({"sort":sort,"app":"desktop","ignoreMaxListHint":true}),
        );
        assert_eq!(names(&sorted), ["Book", "Plan", "a", "张", "李"]);
        assert_eq!(names(&sorted[1]["children"]), ["Day1", "Day2", "Day10"]);
    }
    let reverse = get(&db, json!({"sort":5}));
    assert_eq!(names(&reverse[3]["children"]), ["Day10", "Day2", "Day1"]);
}

#[test]
fn newest_visible_association_orders_ancestors_without_crediting_stale_dates() {
    let mut doc = source("A,B,D/Day10,D/Day2", &["B", "C/New"]);
    doc["Properties"]["custom-sy-tag-created"] = json!(
        json!({"A":20,"B":10,"C/New":90})
            .to_string()
            .replace('"', "&quot;")
    );
    doc["Children"][0]["Properties"]["custom-sy-tag-created"] =
        json!(json!({"B":30,"C/New":25,"D/Day10":100}).to_string());
    let db = populated(doc);
    let tags = get(&db, json!({"sort":16}));
    assert_eq!(names(&tags), ["B", "C", "A", "D"]);
    assert_eq!(tags[0]["count"], 2);
    assert_eq!(tags[1]["count"], 0);
    assert_eq!(names(&tags[3]["children"]), ["Day2", "Day10"]);
}

#[test]
fn type_errors_follow_the_native_optional_request_contract() {
    let db = Store::open(":memory:").unwrap();
    assert_eq!(get(&db, json!({})), json!([]));
    for (field, value, got, expected) in [
        ("sort", json!("4"), "string", "float64"),
        ("ignoreMaxListHint", json!("true"), "string", "bool"),
        ("app", json!(true), "bool", "string"),
    ] {
        assert_eq!(
            db.api(API, &json!({(field):value})),
            json!({"code":-1,"data":null,
            "msg":format!("Field [{field}] has an invalid type: json: cannot unmarshal {got} into Go value of type {expected}")})
        );
    }
}

#[test]
fn list_limit_keeps_the_complete_first_overflowing_subtree() {
    let mut labels = (0..511).map(|i| format!("a{i}")).collect::<Vec<_>>();
    labels.extend(["b/one".to_owned(), "b/two".to_owned(), "c".to_owned()]);
    let db = populated(source(&labels.join(","), &[]));
    let tags = get(&db, json!({"ignoreMaxListHint":false}));
    assert_eq!(tags.as_array().unwrap().len(), 512);
    assert_eq!(names(&tags[511]["children"]), ["one", "two"]);
    let tags = get(&db, json!({"ignoreMaxListHint":true}));
    assert_eq!(tags[512]["name"], "c");
}

#[test]
fn repeated_labels_are_counted_without_expanding_full_titles_per_occurrence() {
    let mut doc = source(&vec!["work"; 9000].join(","), &[]);
    doc["Properties"]["title"] = json!("T".repeat(4000));
    let db = populated(doc);
    // A location response would duplicate the long title over 32 MiB.
    assert!(db.markers(None, true).is_err());
    let tags = get(&db, json!({"sort":16}));
    assert_eq!(tags[0]["count"], 9000);
    assert_eq!(names(&tags), ["work"]);
}

#[test]
fn custom_order_uses_raw_group_paths_then_natural_order_for_visible_unranked_siblings() {
    use std::fs;
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("data");
    let book = data.join("20261130000000-book001");
    fs::create_dir_all(book.join(".siyuan")).unwrap();
    fs::write(book.join(".siyuan/conf.json"), r#"{"name":"order"}"#).unwrap();
    let raw = source(
        "Late,Item10,Item2,Item02",
        &[
            "AT&amp;T/Day2",
            "AT&amp;T/Day10",
            "AT&amp;T/Day11",
            "AT&amp;T/&lt;demo&gt;/one",
            "AT&amp;T/&lt;demo&gt;/two",
            "AT&amp;amp;T/Day2",
            "AT&amp;amp;T/Day10",
        ],
    );
    fs::write(book.join(format!("{DOC}.sy")), raw.to_string()).unwrap();
    fs::create_dir_all(data.join(".siyuan")).unwrap();
    let config = json!({"version":1,"groups":{
        "":["Late","offline","AT&T","AT&amp;T"],
        "AT&T/":["AT&T/Day11","AT&T/hidden","AT&T/<demo>"],
        "AT&T/<demo>/":["AT&T/<demo>/two","AT&T/<demo>/one"],
        "AT&amp;T/":["AT&amp;T/Day10"],
        "offline/":["offline/hidden"]
    }});
    fs::write(data.join(".siyuan/tag-sort.json"), config.to_string()).unwrap();
    let profile = tmp.path().join("notes.sqlite");
    let mut store = Store::open(&profile).unwrap();
    store.import_workspace(&data).unwrap();
    let db = Store::read_only(&profile).unwrap();
    let tree = get(&db, json!({"sort":6}));
    assert_eq!(
        names(&tree),
        ["Late", "AT&T", "AT&amp;T", "Item02", "Item2", "Item10"]
    );
    assert_eq!(tree[1]["count"], 0);
    let children = &tree[1]["children"];
    assert_eq!(names(children), ["Day11", "<demo>", "Day2", "Day10"]);
    assert_eq!(children[1]["label"], "AT&amp;T/&lt;demo&gt;");
    assert_eq!(names(&children[1]["children"]), ["two", "one"]);
    assert_eq!(names(&tree[2]["children"]), ["Day10", "Day2"]);
    assert_eq!(tree[2]["label"], "AT&amp;amp;T");
    let auto = get(&db, json!({"sort":4}));
    assert_eq!(auto[0]["name"], "AT&T");
    assert_eq!(
        names(&auto[0]["children"]),
        ["<demo>", "Day2", "Day10", "Day11"]
    );
    assert_eq!(get(&db, json!({"sort":6})), tree);

    // A standalone notebook has no shared ranking with this workspace.
    // Once its last tagged note leaves the active set, use the order again.
    let foreign = json!({"Type":"NodeDocument","ID":"20261130000003-doc0002","Spec":"2",
        "Properties":{"title":"local","tags":"Local"},"Children":[]});
    let id = store.import(1, vec![foreign.to_string()]).unwrap()[0];
    let combined = get(&db, json!({"sort":6}));
    assert_eq!(combined[0]["name"], "AT&T");
    assert_eq!(combined[0]["children"], auto[0]["children"]);
    store.trash(id, 1, true).unwrap();
    assert_eq!(get(&db, json!({"sort":6})), tree);
}
