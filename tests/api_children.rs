use obobsang::Store;
use serde_json::{Value, json};

const CHILD: &str = "/api/block/getChildBlocks";
const TAIL: &str = "/api/block/getTailChildBlocks";
const PARENT: &str = "/api/block/getUnfoldedParentID";
const FOLD: &str = "/api/block/checkBlockFold";

fn id(i: u32) -> String {
    format!("20261025000000-test{i:03}")
}
fn p(i: u32, text: &str) -> Value {
    json!({"Type":"NodeParagraph","ID":id(i),"Children":[{"Type":"NodeText","Data":text}]})
}

fn fixture(db: &mut Store) -> i64 {
    let doc = json!({"Type":"NodeDocument","ID":id(0),"Spec":"2","Properties":{"title":"孩子"},"Children":[
        {"ID":id(1),"Type":"NodeHeading","HeadingLevel":2,"Properties":{"fold":"1"},"Children":[{"Type":"NodeText","Data":"标题"}]},
        p(2,"内容 & <测试>"),
        {"ID":id(3),"Type":"NodeHeading","HeadingLevel":3,"Children":[{"Type":"NodeText","Data":"下级"}]},
        {"ID":id(4),"Type":"NodeBlockquote","Properties":{"fold":"1"},"Children":[{"Type":"NodeBlockquoteMarker","Data":">"},p(5,"first"),p(6,"second")]},
        {"ID":id(7),"Type":"NodeHeading","HeadingLevel":1,"Children":[{"Type":"NodeText","Data":"结束"}]},
        {"ID":id(8),"Type":"NodeBlockquote","Properties":{"fold":"1"},"Children":[{"Type":"NodeBlockquoteMarker","Data":">"},p(9,"line1"),p(10,"line2")]},
        {"ID":id(11),"Type":"NodeList","ListData":{"Typ":0},"Children":[
            {"ID":id(12),"Type":"NodeListItem","ListData":{"Typ":0},"Children":[p(13,"item one")]},
            {"ID":id(14),"Type":"NodeListItem","ListData":{"Typ":0},"Children":[p(15,"item two")]}
        ]},
        {"ID":id(16),"Type":"NodeParagraph","Properties":{"fold":"1","heading-fold":"1"}},
        {"ID":id(17),"Type":"NodeParagraph","Children":[
            {"Type":"NodeTextMark","TextMarkType":"strong","TextMarkTextContent":"A &amp; B"},
            {"Type":"NodeText","Data":" "},
            {"Type":"NodeTextMark","TextMarkType":"tag","TextMarkTextContent":"tag"},
            {"Type":"NodeTextMark","TextMarkType":"inline-math","TextMarkInlineMathContent":"x&lt;y"},
            {"Type":"NodeTextMark","TextMarkType":"block-ref","TextMarkTextContent":"目标","TextMarkBlockRefSubtype":"s","TextMarkBlockRefID":id(2)}
        ]},
        {"ID":id(18),"Type":"NodeMathBlock","Children":[{"Type":"NodeMathBlockOpenMarker"},{"Type":"NodeMathBlockContent","Data":"x^2"},{"Type":"NodeMathBlockCloseMarker"}]},
        {"ID":id(19),"Type":"NodeThematicBreak","Data":"---"}
    ]});
    db.import(1, vec![doc.to_string()]).unwrap()[0]
}
fn get(db: &Store, path: &str, i: u32) -> Value {
    let res = db.api(path, &json!({"id":id(i)}));
    assert_eq!(res["code"], 0, "{res}");
    res["data"].clone()
}

// Expectations sampled with an isolated native kernel and the same AST.
#[test]
fn child_blocks_include_heading_scope_and_skip_markers() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("data.db");
    fixture(&mut Store::open(&path).unwrap());
    let db = Store::read_only(&path).unwrap();
    assert_eq!(
        get(&db, CHILD, 1),
        json!([
            {"id":id(2),"type":"p","content":"内容 & <测试>","markdown":"内容 & <测试>"},
            {"id":id(3),"type":"h","subType":"h3","content":"下级","markdown":"### 下级"},
            {"id":id(4),"type":"b","content":" firstsecond","markdown":"> first\n>\n> second"}
        ])
    );
    assert_eq!(get(&db, CHILD, 4).as_array().unwrap().len(), 2);
    assert_eq!(
        get(&db, CHILD, 11)[0],
        json!({"id":id(12),"type":"i","subType":"u","content":" item one","markdown":"- item one"})
    );
    let all = get(&db, CHILD, 0);
    assert_eq!(
        all[6],
        json!({"id":id(11),"type":"l","subType":"u","content":" item one item two","markdown":"- item one\n- item two"})
    );
    assert_eq!(all[7], json!({"id":id(16),"type":"p"}));
    assert_eq!(
        all[8],
        json!({"id":id(17),"type":"p","content":"A & B #tag#x&lt;y目标","markdown":"**A &amp; B** #tag#$x&lt;y$((20261025000000-test002 \"目标\"))"})
    );
    assert_eq!(
        all[9],
        json!({"id":id(18),"type":"m","content":"x^2","markdown":"$$\nx^2\n$$"})
    );
    assert_eq!(all[10], json!({"id":id(19),"type":"tb","markdown":"---"}));
    for leaf in [2, 17, 18, 19] {
        assert_eq!(get(&db, CHILD, leaf), json!([]));
    }
}

#[test]
fn tail_reverses_and_counts_blocks_only() {
    let mut db = Store::open(":memory:").unwrap();
    fixture(&mut db);
    let all = get(&db, CHILD, 0);
    let expected: Vec<_> = all.as_array().unwrap().iter().rev().take(7).collect();
    assert_eq!(get(&db, TAIL, 0), json!(expected));
    for n in [json!(0), json!(-2), json!(null), json!(0.8), json!(1e21)] {
        assert_eq!(
            db.api(TAIL, &json!({"id":id(0),"n":n}))["data"],
            json!(expected)
        );
    }
    assert_eq!(
        db.api(TAIL, &json!({"id":id(1),"n":1.9}))["data"],
        json!([all[3]])
    );
    assert_eq!(get(&db, TAIL, 8)[0]["id"], id(10));
    assert_eq!(get(&db, TAIL, 8).as_array().unwrap().len(), 2);
}

#[test]
fn visibility_distinguishes_first_visible_block_and_outer_heading() {
    let mut db = Store::open(":memory:").unwrap();
    fixture(&mut db);
    for (i, parent, folded, hidden) in [
        (0, 0, false, false),
        (1, 1, true, false),
        (2, 1, true, true),
        (3, 1, true, true),
        (4, 1, true, true),
        (5, 1, true, true),
        (6, 1, true, true),
        (7, 7, false, false),
        (8, 8, true, false),
        (9, 8, true, false),
        (10, 8, true, true),
        (13, 13, false, false),
        (16, 16, false, false),
    ] {
        assert_eq!(
            get(&db, FOLD, i),
            json!({"isFolded":folded,"isHidden":hidden,"isRoot":i==0}),
            "{i}"
        );
        assert_eq!(get(&db, PARENT, i), json!({"parentID":id(parent)}), "{i}");
    }
}

#[test]
fn strict_input_and_hidden_trash() {
    let mut db = Store::open(":memory:").unwrap();
    let note = fixture(&mut db);
    for path in [CHILD, TAIL, FOLD, PARENT] {
        assert_eq!(db.api(path, &json!({}))["msg"], "Field [id] is required");
        assert_eq!(
            db.api(path, &json!({"id":null}))["msg"],
            "Field [id] must not be null"
        );
        assert_eq!(
            db.api(path, &json!({"id":42}))["msg"],
            "Field [id] has an invalid type: json: cannot unmarshal number into Go value of type string"
        );
    }
    assert_eq!(
        db.api(TAIL, &json!({"id":id(0),"n":"two"}))["msg"],
        "Field [n] has an invalid type: json: cannot unmarshal string into Go value of type float64"
    );
    assert_eq!(
        db.api(CHILD, &json!({"id":"bad"}))["msg"],
        "invalid ID argument"
    );
    assert_eq!(
        db.api(PARENT, &json!({"id":"bad"}))["data"],
        json!({"parentID":""})
    );
    assert_eq!(
        db.api(CHILD, &json!({"id":id(2),"ids":[id(999)]}))["msg"],
        "block not found"
    );
    db.trash(note, 1, true).unwrap();
    for path in [CHILD, TAIL, PARENT] {
        assert_eq!(
            db.api(path, &json!({"id":id(1)})),
            json!({"code":-1,"msg":"block not found","data":null})
        );
    }
    assert_eq!(
        get(&db, FOLD, 1),
        json!({"isFolded":false,"isHidden":false,"isRoot":false})
    );
}
