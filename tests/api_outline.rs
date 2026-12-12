use obobsang::Store;
use serde_json::{Value, json};

const OUTLINE: &str = "/api/outline/getDocOutline";
const NUMBERS: &str = "/api/outline/getDocHeadingNumbers";
const DOC: &str = "20261027110100-doc0001";
const H1: &str = "20261027110102-head001";
const H2: &str = "20261027110104-head002";
const H3: &str = "20261027110106-head003";
const LAST: &str = "20261027110108-head004";

fn text(value: &str) -> Value {
    json!({"Type":"NodeText","Data":value})
}
fn heading(id: &str, level: u8, parts: Vec<Value>) -> Value {
    json!({"Type":"NodeHeading","ID":id,"HeadingLevel":level,"Children":parts})
}
fn import(db: &mut Store, number: bool, nodes: Vec<Value>) -> i64 {
    let mut root = json!({"Type":"NodeDocument","ID":DOC,"Spec":"2",
        "Properties":{"title":"A &amp; B &lt;x&gt;"},"Children":nodes});
    if number {
        root["Properties"]["custom-sy-heading-number"] = json!("true");
    }
    db.import(1, vec![root.to_string()]).unwrap()[0]
}
fn get(db: &Store, path: &str, body: Value) -> Value {
    let res = db.api(path, &body);
    assert_eq!(res["code"], 0, "{path} {body}: {res}");
    assert_eq!(res["msg"], "");
    res["data"].clone()
}

#[test]
fn native_outline_uses_search_paths_then_search_blocks_and_default_expanded_state() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("outline.sqlite");
    let mut db = Store::open(&path).unwrap();
    let mut second = heading(H2, 2, vec![]);
    second["Properties"] = json!({"fold":"1","name":"ignored","bookmark":"keep"});
    let mut last = heading(LAST, 1, vec![text("第二节")]);
    last["Properties"] = json!({"style":"color: red; font-size: 23px;"});
    let note = import(
        &mut db,
        true,
        vec![
            heading(
                H1,
                1,
                vec![
                    text(" <&> \" '  ok"),
                    json!({"Type":"NodeTextMark","TextMarkType":"strong em","TextMarkTextContent":"A &amp; B"}),
                ],
            ),
            second,
            heading(H3, 5, vec![text("更深一层")]),
            last,
        ],
    );
    let source = db.original(note).unwrap();
    drop(db);
    let db = Store::read_only(&path).unwrap();
    let box_id = get(&db, "/api/block/getBlockInfo", json!({"id":DOC}))["box"].clone();
    let outline = get(&db, OUTLINE, json!({"id":DOC}));
    assert_eq!(
        get(&db, OUTLINE, json!({"id":H2,"notebook":123,"preview":null})),
        outline
    );
    assert_eq!(outline.as_array().unwrap().len(), 2);
    let first = &outline[0];
    assert_eq!(
        first["name"],
        "&nbsp;&lt;&amp;&gt;&nbsp;&quot;&nbsp;'&nbsp;&nbsp;ok<span data-type=\"strong em\">A &amp; B</span>"
    );
    assert_eq!(first["count"], 1);
    assert_eq!(first["number"], "1");
    assert_eq!(first["blocks"][0]["content"], "");
    assert_eq!(first["blocks"][0]["folded"], false);
    assert_eq!(first["blocks"][0]["number"], "1.1");
    assert_eq!(
        first["blocks"][0]["children"][0],
        json!({
            "box":box_id,"path":format!("/{DOC}.sy"),"hPath":"","id":H3,"rootID":DOC,
            "parentID":"","name":"","alias":"","memo":"","tag":"","content":"更深一层",
            "number":"1.1.1","fcontent":"","markdown":"","folded":false,"type":"NodeHeading",
            "subType":"h5","refText":"","refs":null,"defID":"","defPath":"","ial":null,
            "children":null,"depth":2,"count":0,"refCount":0,"sort":0,"created":"",
            "updated":"","riffCardID":"","riffCard":null
        })
    );
    assert_eq!(
        outline[1],
        json!({
            "id":LAST,"box":box_id,"name":"<span style=\"color: red; font-size: inherit;\">第二节</span>",
            "nameIsHTML":true,"number":"2","hPath":"","type":"outline","nodeType":"NodeHeading",
            "subType":"h1","depth":0,"count":0,"folded":false,"updated":"","created":""
        })
    );
    assert_eq!(
        get(&db, NUMBERS, json!({"id":H3})),
        json!({(H1):"1",(H2):"1.1",(H3):"1.1.1",(LAST):"2"})
    );
    assert_eq!(db.original(note).unwrap(), source);
    assert!(db.history(note).unwrap().is_empty());
    let mut display = db.display_document(note, 1).unwrap();
    assert_eq!(
        obobsang::api::heading_numbers(&display).unwrap(),
        get(&db, NUMBERS, json!({"id":DOC}))
    );
    display["Properties"]["custom-sy-heading-number"] = json!("false");
    assert_eq!(obobsang::api::heading_numbers(&display).unwrap(), json!({}));
}

#[test]
fn preview_inserts_an_unnumbered_title_and_compresses_skipped_levels() {
    let mut db = Store::open(":memory:").unwrap();
    import(
        &mut db,
        true,
        vec![
            heading(H1, 2, vec![text("甲")]),
            heading(H2, 5, vec![text("乙")]),
            heading(H3, 3, vec![text("丙")]),
            heading(LAST, 1, vec![text("丁")]),
        ],
    );
    let outline = get(&db, OUTLINE, json!({"id":DOC,"preview":true}));
    assert_eq!(outline[0]["id"], DOC);
    assert_eq!(outline[0]["name"], "A&nbsp;&amp;&nbsp;B&nbsp;&lt;x&gt;");
    assert!(outline[0].get("number").is_none());
    let first = &outline[0]["blocks"][0];
    assert_eq!(first["number"], "1");
    assert_eq!(first["depth"], 1);
    assert_eq!(first["count"], 2);
    assert_eq!(first["children"][0]["number"], "1.1");
    assert_eq!(first["children"][1]["number"], "1.2");
    assert_eq!(outline[1]["number"], "2");
    assert_eq!(
        get(&db, NUMBERS, json!({"id":DOC,"preview":true})),
        json!({(H1):"1",(H2):"1.1",(H3):"1.2",(LAST):"2"})
    );
}

#[test]
fn heading_collection_keeps_lists_and_superblocks_but_skips_excluded_subtrees() {
    let mut db = Store::open(":memory:").unwrap();
    let mut nodes = vec![];
    for (i, kind) in [
        "NodeBlockquote",
        "NodeCallout",
        "NodeTabItem",
        "NodeBlockQueryEmbed",
    ]
    .iter()
    .enumerate()
    {
        nodes.push(json!({"Type":kind,"Children":[heading(&format!("excluded-{i}"),1,vec![text("hidden")])]}));
    }
    nodes.push(json!({"Type":"NodeList","Children":[{"Type":"NodeListItem","Children":[heading(H1,1,vec![])]}]}));
    nodes.push(json!({"Type":"NodeSuperBlock","Children":[heading(H2,3,vec![text("可见")])]}));
    import(&mut db, true, nodes);
    assert_eq!(
        get(&db, NUMBERS, json!({"id":DOC})),
        json!({(H1):"1",(H2):"1.1"})
    );
    let outline = get(&db, OUTLINE, json!({"id":DOC}));
    assert_eq!(outline.as_array().unwrap().len(), 1);
    assert_eq!(outline[0]["name"], "");
    assert_eq!(outline[0]["blocks"][0]["content"], "可见");
}

#[test]
fn inline_markup_preserves_lute_boundaries_and_escapes_untrusted_document_content() {
    let mut db = Store::open(":memory:").unwrap();
    let mut h = heading(
        H1,
        1,
        vec![
            json!({"Type":"NodeTextMark","TextMarkType":"code","TextMarkTextContent":"x &lt; y"}),
            json!({"Type":"NodeTextMark","TextMarkType":"block-ref","TextMarkBlockRefSubtype":"d","TextMarkBlockRefID":DOC}),
            json!({"Type":"NodeTextMark","TextMarkType":"inline-math","TextMarkInlineMathContent":"x^2"}),
            json!({"Type":"NodeEmoji","Children":[{"Type":"NodeEmojiUnicode","Data":"🌱"}]}),
        ],
    );
    h["Properties"] = json!({"style":"font-family: &quot;Times New Roman&quot;;"});
    let mut unsafe_heading = heading(
        H2,
        1,
        vec![
            json!({"Type":"NodeTextMark","TextMarkType":"strong","TextMarkTextContent":"<img src=x>"}),
            json!({"Type":"NodeImage","Children":[{"Type":"NodeLinkText","Data":"safe alt"},{"Type":"NodeLinkDest","Data":"https://example.invalid/image.png"}]}),
            json!({"Type":"NodeTextMark","TextMarkType":"a","TextMarkAHref":"javascript:bad","TextMarkTextContent":"link"}),
        ],
    );
    unsafe_heading["Properties"] =
        json!({"style":"color:red; background-image:url(https://example.invalid/style.png)"});
    import(&mut db, false, vec![h, unsafe_heading]);
    let outline = get(&db, OUTLINE, json!({"id":DOC}));
    assert!(outline[0].get("number").is_none());
    assert_eq!(
        outline[0]["name"],
        format!(
            "<span style=\"font-family: &#34;Times New Roman&#34;;\">\u{200b}<span data-type=\"code\">\u{2060}x &lt; y</span>\u{200b}<span data-type=\"block-ref\" data-subtype=\"d\" data-id=\"{DOC}\">{DOC}</span><span data-type=\"inline-math\" data-subtype=\"math\" data-content=\"x^2\" contenteditable=\"false\" class=\"render-node\"></span>🌱</span>"
        )
    );
    assert_eq!(
        outline[1]["name"],
        "<span data-type=\"strong\">&lt;img src=x&gt;</span>safe&nbsp;alt<span data-type=\"a\" data-href=\"\">link</span>"
    );
}

#[test]
fn request_contract_distinguishes_null_empty_invalid_and_missing_results() {
    let mut db = Store::open(":memory:").unwrap();
    let note = import(&mut db, false, vec![]);
    assert_eq!(get(&db, OUTLINE, json!({"id":DOC})), Value::Null);
    assert_eq!(
        get(&db, NUMBERS, json!({"id":DOC,"preview":"yes"})),
        json!({})
    );
    assert_eq!(
        get(&db, OUTLINE, json!({"id":DOC,"preview":true}))[0]["id"],
        DOC
    );
    assert_eq!(get(&db, NUMBERS, json!({"id":42})), Value::Null);
    for (key, body, expected) in [
        ("id", json!({"id":42}), "string"),
        ("preview", json!({"id":DOC,"preview":42}), "bool"),
    ] {
        let error = db.api(OUTLINE, &body);
        assert_eq!(error["code"], -1);
        assert_eq!(
            error["msg"],
            format!(
                "Field [{key}] has an invalid type: json: cannot unmarshal number into Go value of type {expected}"
            )
        );
    }
    db.trash(note, 1, true).unwrap();
    for endpoint in [OUTLINE, NUMBERS] {
        assert_eq!(get(&db, endpoint, json!({})), Value::Null);
        assert_eq!(
            get(&db, endpoint, json!({"id":null,"preview":42})),
            Value::Null
        );
        assert_eq!(
            db.api(endpoint, &json!({"id":format!(" {DOC} ")})),
            json!({"code":-1,"msg":"invalid ID argument","data":null})
        );
        for key in [DOC, H1] {
            assert_eq!(
                db.api(endpoint, &json!({"id":key})),
                json!({"code":1,"msg":"tree not found","data":null})
            );
        }
    }
}
