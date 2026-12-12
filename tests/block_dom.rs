use obobsang::{
    Draft, Error, Store,
    block_dom::{parse, render, render_many},
};
use serde_json::{Value, json};

fn id(n: usize) -> String {
    format!("20261125153300-dom{n:04}")
}
fn text(n: usize, s: &str) -> Value {
    json!({"ID":id(n),"Type":"NodeParagraph","Properties":{"id":id(n),"updated":"20261125153300"},
           "Children":[{"Type":"NodeText","Data":s}]})
}
fn note(parts: Vec<Value>) -> String {
    json!({"ID":id(0),"Type":"NodeDocument","Spec":"5","Properties":{"title":"原文"},"Children":parts}).to_string()
}
fn quoted() -> Value {
    json!({"ID":id(10),"Type":"NodeBlockquote","Properties":{"id":id(10),"custom-test":"值"},"Extra":{"hidden":12},
        "Children":[{"Type":"NodeBlockquoteMarker","Data":">","Extra":3},
                    text(11,"原句"),text(12,"末句")]})
}
fn marked() -> Value {
    let mut p = text(1, "<script>alert('中文')</script> &amp;\n");
    p["Children"].as_array_mut().unwrap().extend([
        json!({"Type":"NodeTextMark","TextMarkType":"strong em","TextMarkTextContent":"A &amp; B","Properties":{"style":"color: var(--b3-font-color1);"}}),
        json!({"Type":"NodeKramdownSpanIAL","Data":"{: style=\"color: var(--b3-font-color1);\"}"}),
        json!({"Type":"NodeTextMark","TextMarkType":"a","TextMarkTextContent":"链接","TextMarkAHref":"https://example.org/?q=1&amp;b=2"}),
        json!({"Type":"NodeTextMark","TextMarkType":"inline-math","TextMarkInlineMathContent":"x &lt; 2"}),
        json!({"Type":"NodeTextMark","TextMarkType":"block-ref","TextMarkBlockRefID":id(11),"TextMarkBlockRefSubtype":"s","TextMarkTextContent":"原句"}),
    ]);
    p
}

#[test]
fn round_trip_safe_markup_entities_and_legacy_breaks() {
    let p = marked();
    let dom = render(&p).unwrap();
    assert!(!dom.contains("<script>"));
    assert!(dom.contains("&lt;script&gt;") && dom.contains("&amp;amp;"));
    assert!(dom.contains("A &amp; B") && dom.contains("x &lt; 2"));
    assert_eq!(parse(&dom).unwrap(), vec![p]);
    let dom = dom
        .replace('\n', "<br/>")
        .replace(" data-node-index=\"1\"", "")
        .replace('\u{200b}', "");
    assert_eq!(
        render_many(&parse(&dom).unwrap()).unwrap(),
        render(&marked()).unwrap()
    );
    let code = json!({"ID":id(2),"Type":"NodeCodeBlock","Children":[
        {"Type":"NodeCodeBlockFenceOpenMarker"},{"Type":"NodeCodeBlockFenceInfoMarker"},
        {"Type":"NodeCodeBlockCode","Data":"a\n```\nb"},{"Type":"NodeCodeBlockFenceCloseMarker"}]});
    let parsed = parse(&render(&code).unwrap()).unwrap();
    assert_eq!(parsed[0]["Children"][0]["Data"], "````");
    assert_eq!(parsed[0]["Children"][2]["Data"], "a\n```\nb");
}

#[test]
fn rejects_hidden_nodes_extra_attributes_unsafe_urls_and_unknown_fields() {
    let dom = render(&marked()).unwrap();
    for bad in [
        format!("{dom}{dom}"),
        format!("text{dom}"),
        format!("{dom}<!--xx-->"),
        dom.replace("class=\"p\"", "class=\"p\" class=\"p\""),
        dom.replace("class=\"p\"", "class=\"p\" onclick=\"evil()\""),
        dom.replace("class=\"p\"", "class=\"p\" custom-sy-table-rich=\"1\""),
        dom.replace("class=\"p\"", "class=\"p\" custom-av-field=\"1\""),
        dom.replace("class=\"p\"", "class=\"p\" id=\"new\""),
        dom.replace("链接", "<svg><use xlink:href=\"#iconN\"></use></svg>"),
        dom.replace("链接", "<script>bad</script>"),
        dom.replace("链接", "<img src=x>"),
        dom.replace("strong em", "strong future"),
        dom.replace("https:", "jav&#97;script:"),
        dom.replace("https:", "file:"),
        dom.replace("https:", "data:"),
        dom.replace(
            "color: var(--b3-font-color1)",
            "background-image: url(https://example.org)",
        ),
        dom.replace("contenteditable=\"true\"", "contenteditable=\"false\""),
        dom.replace("data-node-index=\"1\"", "data-node-index=\"0\""),
        dom.replace("</span>", ""),
        "<div>".repeat(1024),
    ] {
        assert!(parse(&bad).is_err(), "accepted {bad}");
    }
    let mut p = marked();
    p["Children"][0]["UnknownExtension"] = json!(true);
    assert!(render(&p).is_err());
    p = marked();
    p["Children"][1]["TextMarkInlineMemoContent"] = json!("保密");
    assert!(render(&p).is_err());
    p = marked();
    p["Children"][1]["Properties"]["style"] = json!("background: url(file:///tmp/)");
    assert!(render(&p).is_err());
    p = marked();
    p["Type"] = json!("NodeBlockQueryEmbed");
    assert!(render(&p).is_err());
}

#[test]
fn atomic_revision_metadata_history_and_original() {
    let mut db = Store::open(":memory:").unwrap();
    let raw = note(vec![quoted(), marked()]);
    let doc = db.import(1, vec![raw.clone()]).unwrap()[0];
    let before = db.document(doc, 1).unwrap();
    let html = render(&quoted()).unwrap();
    assert_eq!(db.replace_block_dom(doc, 1, &id(10), &html).unwrap(), 1);
    for bad in [
        html.replace("原句", "修改").replace(&id(11), &id(20)),
        html.replace("custom-test=\"值\"", "custom-test=\"污染\""),
        html.replace(&id(10), &id(5)),
        html.replace(&id(11), &id(12)),
        format!("{html}{}", render(&text(9, "附加")).unwrap()),
    ] {
        assert!(db.replace_block_dom(doc, 1, &id(10), &bad).is_err());
    }
    assert_eq!(db.document(doc, 1).unwrap(), before);
    let edit = html.replace("原句", "修改");
    assert_eq!(db.replace_block_dom(doc, 1, &id(10), &edit).unwrap(), 2);
    let tree = db.document(doc, 2).unwrap();
    let quote = &tree["Children"][0];
    assert_eq!(quote["Extra"]["hidden"], 12);
    assert_eq!(quote["Children"][0], quoted()["Children"][0]);
    assert_eq!(quote["Children"][1]["Children"][0]["Data"], "修改");
    assert_eq!(quote["Children"][2], quoted()["Children"][2]);
    assert_eq!(
        quote["Properties"]["updated"],
        quote["Children"][1]["Properties"]["updated"]
    );
    assert!(quote["Properties"]["updated"].is_string());
    assert_eq!(tree["Children"][1], marked());
    assert!(matches!(
        db.replace_block_dom(doc, 1, &id(10), &html),
        Err(Error::Conflict)
    ));
    let insert = render_many(&[text(20, "新增甲"), text(21, "新增乙")]).unwrap();
    assert!(db.insert_block_dom(doc, 2, 4, &insert).is_err());
    assert_eq!(db.insert_block_dom(doc, 2, 1, &insert).unwrap(), 3);
    assert!(db.insert_block_dom(doc, 3, 1, &insert).is_err());
    let result = db.api("/api/block/getBlockDOM", &json!({"id":id(21)}));
    assert!(result["data"]["dom"].as_str().unwrap().contains("新增乙"));
    assert_eq!(db.original(doc).unwrap(), raw);
    assert_eq!(db.restore(doc, 3, 1).unwrap(), 4);
    assert_eq!(db.document(doc, 4).unwrap(), before);
    assert_eq!(
        db.api("/api/block/getBlockDOM", &json!({"id":id(20)}))["code"],
        -1
    );
}

#[test]
fn reject_plain_trashed_and_colliding_ids() {
    let mut db = Store::open(":memory:").unwrap();
    let first = db.import(1, vec![note(vec![quoted()])]).unwrap()[0];
    let second = db
        .import(1, vec![note(vec![text(4, "二")]).replace(&id(0), &id(3))])
        .unwrap()[0];
    let plain = db
        .create(
            1,
            Draft {
                title: "草稿".into(),
                body: "正文".into(),
            },
        )
        .unwrap();
    let html = render(&text(6, "新")).unwrap();
    assert!(db.insert_block_dom(plain, 1, 0, &html).is_err());
    assert!(!db.get(plain).unwrap().structured);
    db.trash(first, 1, true).unwrap();
    let rev = db.get(first).unwrap().revision;
    assert!(matches!(
        db.insert_block_dom(first, rev, 0, &html),
        Err(Error::Conflict)
    ));
    assert!(
        db.insert_block_dom(second, 1, 0, &render(&text(11, "重复")).unwrap())
            .is_err()
    );
    assert_eq!(db.get(second).unwrap().revision, 1);
    assert_eq!(
        db.api("/api/block/getBlockDOM", &json!({"id":id(11)}))["code"],
        -1
    );
}

#[test]
fn folded_headings_are_derived_per_sibling_scope_and_not_stored() {
    let mut h = text(1, "标题");
    h["Type"] = json!("NodeHeading");
    h["HeadingLevel"] = json!(2);
    h["Properties"]["fold"] = json!("1");
    let mut end = h.clone();
    end["ID"] = json!(id(5));
    end["Properties"] = json!({"id":id(5)});
    let mut db = Store::open(":memory:").unwrap();
    let doc = db
        .import(1, vec![note(vec![h, quoted(), end, text(6, "结束")])])
        .unwrap()[0];
    let get = |n| {
        db.api("/api/block/getBlockDOM", &json!({"id":id(n)}))["data"]["dom"]
            .as_str()
            .unwrap()
            .to_string()
    };
    assert_eq!(get(0).matches("parent-heading").count(), 1);
    assert!(get(10).contains(&format!("parent-heading=\"{}\"", id(1))));
    assert!(!get(11).contains("parent-heading"));
    assert!(!get(6).contains("parent-heading"));
    db.replace_block_dom(doc, 1, &id(10), &get(10).replace("原句", "新句"))
        .unwrap();
    assert!(
        !db.document(doc, 2)
            .unwrap()
            .to_string()
            .contains("parent-heading")
    );
}

#[test]
fn spin_route_is_bounded_and_never_executes_embeds() {
    let db = Store::open(":memory:").unwrap();
    let spin = |dom: &str| db.api("/api/lute/spinBlockDOM", &json!({"dom":dom}));
    assert_eq!(spin(&"x".repeat(1024 * 1024 + 1))["code"], 413);
    assert_eq!(
        spin("<script>location.href='file://x'</script>")["code"],
        -1
    );
    assert_eq!(spin(&render(&marked()).unwrap())["code"], 0);
    assert_eq!(spin("")["data"]["dom"], "");
    assert_ne!(
        db.api("/api/lute/html2BlockDOM", &json!({"html":"abc"}))["code"],
        0
    );
}

#[test]
fn duplicate_ids_in_another_subtree_or_document_cannot_be_replaced() {
    let mut db = Store::open(":memory:").unwrap();
    let duplicate = note(vec![quoted(), text(11, "同 ID")]);
    let doc = db.import(1, vec![duplicate]).unwrap()[0];
    let update = render(&quoted()).unwrap().replace("原句", "覆盖");
    assert!(db.replace_block_dom(doc, 1, &id(10), &update).is_err());
    let second = db
        .import(1, vec![note(vec![quoted()]).replace(&id(0), &id(40))])
        .unwrap()[0];
    assert!(db.replace_block_dom(second, 1, &id(10), &update).is_err());
    assert_eq!(db.get(doc).unwrap().revision, 1);
    assert_eq!(db.get(second).unwrap().revision, 1);
    assert_eq!(
        db.api("/api/block/getBlockDOM", &json!({"id":id(10)}))["code"],
        -1
    );
}

#[test]
fn readonly_shortcuts_keep_identity_and_do_not_materialize_changes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("read-only.sqlite");
    let note_id = Store::open(&path)
        .unwrap()
        .import(1, vec![note(vec![text(1, "普通")])])
        .unwrap()[0];
    let db = Store::read_only(&path).unwrap();
    let dom = db.api("/api/block/getBlockDOM", &json!({"id":id(1)}))["data"]["dom"]
        .as_str()
        .unwrap()
        .to_owned();
    let spin = |s: &str| {
        db.api(
            "/api/lute/spinBlockDOM",
            &json!({"dom":dom.replace("普通",s)}),
        )
    };
    for (s, typ) in [
        ("## 标题", "NodeHeading"),
        ("- 项目", "NodeList"),
        ("1. 项目", "NodeList"),
        ("&gt; 引用", "NodeBlockquote"),
        ("**文字**", "NodeParagraph"),
    ] {
        let response = spin(s);
        let tree = parse(response["data"]["dom"].as_str().unwrap()).unwrap();
        assert_eq!(tree[0]["Type"], typ);
        assert_eq!(tree[0]["ID"], id(1));
    }
    for s in [
        "[链接](javascript:alert)",
        "{{sql}}",
        "![图片](assets/test.jpg)",
        "{: custom-test=123}",
    ] {
        assert_eq!(spin(s)["code"], -1);
    }
    let note = db.get(note_id).unwrap();
    assert_eq!(note.revision, 1);
    assert!(note.body.contains("普通"));
}

#[test]
fn update_code_and_checked_task_keeps_body_id_and_nested_metadata() {
    let mut db = Store::open(":memory:").unwrap();
    let code = json!({"ID":id(1),"Type":"NodeCodeBlock","Children":[
        {"Type":"NodeCodeBlockFenceOpenMarker","Data":"```"},{"Type":"NodeCodeBlockFenceInfoMarker"},
        {"ID":id(2),"Type":"NodeCodeBlockCode","Data":"旧代码","Extra":true},
        {"Type":"NodeCodeBlockFenceCloseMarker","Data":"```"}]});
    let mut list = json!({"ID":id(3),"Type":"NodeList","ListData":{"Typ":3},"Children":[
        {"ID":id(4),"Type":"NodeListItem","ListData":{"Typ":3},"Children":[
            {"Type":"NodeTaskListItemMarker","TaskListItemChecked":false,"Data":"[ ]","Extra":"备注"},text(5,"任务")
        ]}
    ]});
    let doc = db
        .import(1, vec![note(vec![code.clone(), list.clone()])])
        .unwrap()[0];
    let html = render(&code).unwrap().replace("旧代码", "新代码\n```");
    let rev = db.replace_block_dom(doc, 1, &id(1), &html).unwrap();
    list["Children"][0]["Children"][0]["TaskListItemChecked"] = json!(true);
    list["Children"][0]["Children"][0]["Data"] = json!("[X]");
    let next = db
        .replace_block_dom(doc, rev, &id(3), &render(&list).unwrap())
        .unwrap();
    let root = db.document(doc, next).unwrap();
    let code = &root["Children"][0]["Children"];
    assert_eq!(code[0]["Data"], "````");
    assert_eq!(code[2]["ID"], id(2));
    assert_eq!(code[2]["Extra"], true);
    assert_eq!(code[2]["Data"], "新代码\n```");
    let item = &root["Children"][1]["Children"][0];
    assert_eq!(item["ListData"]["Checked"], true);
    assert_eq!(item["Children"][0]["TaskListItemMarker"], 88);
    assert_eq!(item["Children"][0]["Extra"], "备注");
}
