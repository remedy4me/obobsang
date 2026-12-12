use obobsang::Store;
use serde_json::{Value, json};

const ORDER: &str = "/api/block/getDocBlocksOrders";
const INDEX: &str = "/api/block/getBlockIndex";
const MANY: &str = "/api/block/getBlocksIndexes";
const SIBLING: &str = "/api/block/getBlockSiblingID";
const HEADING: &str = "/api/block/getHeadingChildrenIDs";

fn id(n: u32) -> String {
    format!("20260728000100-{n:07}")
}
fn ids(ns: &[u32]) -> Vec<String> {
    ns.iter().map(|n| id(*n)).collect()
}
fn node(kind: &str, n: u32, kids: Vec<Value>) -> Value {
    json!({"Type":kind,"ID":id(n),"Children":kids})
}
fn paragraph(n: u32) -> Value {
    node(
        "NodeParagraph",
        n,
        vec![json!({"Type":"NodeText","Data":"内容"})],
    )
}
fn heading(n: u32, level: u8) -> Value {
    json!({"Type":"NodeHeading","ID":id(n),"HeadingLevel":level})
}
fn doc(n: u32, kids: Vec<Value>) -> String {
    json!({"Type":"NodeDocument","ID":id(n),"Spec":"2","Properties":{"title":"测试"},"Children":kids}).to_string()
}
fn list() -> Value {
    node(
        "NodeList",
        2,
        vec![
            node("NodeListItem", 3, vec![paragraph(4)]),
            node(
                "NodeListItem",
                5,
                vec![
                    paragraph(6),
                    node(
                        "NodeList",
                        7,
                        vec![
                            node("NodeListItem", 8, vec![paragraph(9)]),
                            node("NodeListItem", 10, vec![paragraph(11)]),
                        ],
                    ),
                ],
            ),
            node("NodeListItem", 12, vec![paragraph(13)]),
        ],
    )
}
fn setup(db: &mut Store) -> Vec<i64> {
    db.import(
        1,
        vec![
            doc(
                0,
                vec![
                    heading(1, 1),
                    list(),
                    node("NodeBlockquote", 14, vec![paragraph(15), paragraph(16)]),
                    node("NodeTable", 17, vec![node("NodeTableRow", 18, vec![])]),
                    json!({"Type":"NodeParagraph"}),
                    node("NodeKramdownBlockIAL", 19, vec![]),
                ],
            ),
            doc(20, vec![paragraph(21), paragraph(22)]),
            doc(30, vec![]),
        ],
    )
    .unwrap()
}
fn ask(db: &Store, path: &str, args: Value) -> Value {
    let response = db.api(path, &args);
    assert_eq!(response["code"], 0, "{path} {args}: {response}");
    assert_eq!(response["msg"], "");
    response["data"].clone()
}
fn get(db: &Store, path: &str, n: u32) -> Value {
    ask(db, path, json!({"id":id(n)}))
}
fn reject(db: &Store, path: &str, args: Value) {
    let response = db.api(path, &args);
    assert_eq!(response["code"], -1, "{path} {args}: {response}");
    assert!(response["data"].is_null());
    assert!(!response["msg"].as_str().unwrap().is_empty());
}

#[test]
fn read_only_orders_are_preorder_without_root_table_rows_anonymous_nodes_or_ials() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("order.sqlite");
    let notes = setup(&mut Store::open(&path).unwrap());
    let db = Store::read_only(&path).unwrap();
    let expected = (1..=17).map(id).collect::<Vec<_>>();
    assert_eq!(
        ask(&db, ORDER, json!({"id":format!(" {}\n",id(0))})),
        json!(expected)
    );
    assert_eq!(get(&db, ORDER, 30), json!([]));
    assert_eq!(get(&db, INDEX, 30), 0);
    assert_eq!(get(&db, INDEX, 9), 2);
    assert_eq!(ask(&db, MANY, json!({"ids":[id(9)]})), json!({(id(9)):2}));
    assert_eq!(get(&db, SIBLING, 6)["parent"], id(5));
    assert_eq!(get(&db, HEADING, 20), Value::Null);
    assert_eq!(db.get(notes[0]).unwrap().revision, 1);
    assert!(db.history(notes[0]).unwrap().is_empty());
}

#[test]
fn indexes_use_the_first_document_and_preserve_the_models_distinct_root_conventions() {
    let mut db = Store::open(":memory:").unwrap();
    setup(&mut db);
    // Five named top-level blocks including the IAL. An unnamed paragraph
    // does not advance the counter. Batch lookup starts the document at zero.
    for (n, index) in [
        (0, 5),
        (1, 1),
        (2, 2),
        (11, 2),
        (15, 3),
        (17, 4),
        (19, 5),
        (22, 2),
    ] {
        assert_eq!(get(&db, INDEX, n), index);
    }
    assert_eq!(
        ask(&db, MANY, json!({"ids":ids(&[9,9,0,15,1,22,9,17,19])})),
        json!({(id(9)):2,(id(0)):0,(id(15)):3,(id(1)):1,(id(22)):0,(id(17)):4,(id(19)):5})
    );
    assert_eq!(
        ask(&db, MANY, json!({"ids":ids(&[22,9])})),
        json!({(id(22)):2,(id(9)):0})
    );
    assert_eq!(ask(&db, MANY, json!({"ids":[]})), json!({}));
}

#[test]
fn siblings_prefer_container_neighbors_and_fall_back_to_outer_list_items() {
    let mut db = Store::open(":memory:").unwrap();
    setup(&mut db);
    // The document itself has no parent. A paragraph in a quotation uses
    // its container's neighbors before considering its own adjacent nodes.
    for (n, parent, prev, next) in [
        (0, None, None, None),
        (1, Some(0), None, Some(2)),
        (2, Some(0), Some(1), Some(14)),
        (15, Some(14), Some(2), Some(17)),
        (3, Some(0), None, Some(5)),
        (6, Some(5), Some(3), Some(12)),
        (7, Some(5), Some(3), Some(12)),
        (8, Some(5), None, Some(10)),
        (9, Some(5), Some(3), Some(10)),
        (11, Some(5), Some(8), Some(12)),
    ] {
        let key = |v: Option<u32>| v.map(id).unwrap_or_default();
        assert_eq!(
            get(&db, SIBLING, n),
            json!({"parent":key(parent),"previous":key(prev),"next":key(next)}),
            "block {n}"
        );
    }
}

#[test]
fn heading_ranges_are_siblings_only_and_stop_at_peer_ancestor_or_super_block_end() {
    let mut db = Store::open(":memory:").unwrap();
    db.import(
        1,
        vec![doc(
            0,
            vec![
                heading(1, 2),
                node("NodeKramdownBlockIAL", 2, vec![]),
                paragraph(3),
                heading(4, 3),
                node("NodeBlockquote", 5, vec![paragraph(6)]),
                heading(7, 2),
                node(
                    "NodeSuperBlock",
                    8,
                    vec![
                        json!({"Type":"NodeSuperBlockOpenMarker"}),
                        heading(9, 4),
                        paragraph(10),
                        paragraph(11),
                        json!({"Type":"NodeSuperBlockCloseMarker"}),
                        paragraph(12),
                    ],
                ),
                heading(13, 1),
            ],
        )],
    )
    .unwrap();
    for (n, expected) in [
        (1, vec![3, 4, 5]),
        (4, vec![5]),
        (7, vec![8]),
        (9, vec![10, 11]),
    ] {
        assert_eq!(get(&db, HEADING, n), json!(ids(&expected)));
    }
    for n in [0, 3, 13, 99] {
        assert_eq!(get(&db, HEADING, n), Value::Null);
    }
}

#[test]
fn invalid_arguments_missing_and_trashed_documents_follow_each_endpoint_contract() {
    let mut db = Store::open(":memory:").unwrap();
    let notes = setup(&mut db);
    for route in [ORDER, SIBLING, INDEX, HEADING] {
        for body in [
            json!({}),
            json!({"ids":[]}),
            json!({"id":1}),
            json!({"id":null}),
        ] {
            reject(&db, route, body);
        }
    }
    for key in ["invalid".to_owned(), " ".to_owned(), id(1), id(99)] {
        reject(&db, ORDER, json!({"id":key}));
    }
    for body in [
        json!({}),
        json!({"ids":null}),
        json!({"ids":id(0)}),
        json!({"ids":[id(0),null]}),
        json!({"ids":[42]}),
        json!({"ids":vec![id(1);501]}),
    ] {
        reject(&db, MANY, body);
    }
    assert_eq!(ask(&db, INDEX, json!({"id":"invalid"})), 0);
    assert_eq!(
        ask(
            &db,
            SIBLING,
            json!({"id":id(1),"ids":[false,null],"notebook":"plain"})
        ),
        get(&db, SIBLING, 1)
    );
    reject(&db, SIBLING, json!({"id":id(1),"ids":[id(99)]}));
    db.trash(notes[1], 1, true).unwrap();
    for n in [21, 99] {
        assert_eq!(get(&db, INDEX, n), 0);
        assert_eq!(get(&db, HEADING, n), Value::Null);
        reject(&db, SIBLING, json!({"id":id(n)}));
        reject(&db, MANY, json!({"ids":[id(1),id(n)]}));
    }
    reject(&db, ORDER, json!({"id":id(20)}));
}
