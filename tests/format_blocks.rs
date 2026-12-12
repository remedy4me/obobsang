use obobsang::{Error, Store, blocks::Edit};
use serde_json::{Value, json};

fn document(children: Value) -> (Store, i64) {
    let mut store = Store::open(":memory:").unwrap();
    let source = json!({"Type":"NodeDocument","ID":"root","Spec":"2","Properties":{"title":"format"},"Children":children});
    let id = store.import(1, vec![source.to_string()]).unwrap()[0];
    (store, id)
}

fn paragraph(id: &str, text: &str) -> Value {
    json!({"Type":"NodeParagraph","ID":id,"Children":[{"Type":"NodeText","Data":text}]})
}

fn select(first: &[usize], start: usize, last: &[usize], end: usize, style: &str) -> Edit {
    Edit::FormatBlocks {
        first: first.into(),
        start,
        last: last.into(),
        end,
        style: style.into(),
    }
}

fn text(path: &[usize], value: &str) -> Edit {
    Edit::Text {
        path: path.into(),
        text: value.into(),
    }
}

#[test]
fn mixed_selection_toggles_globally_preserving_utf16_entities_and_unselected_leaves() {
    let reference = json!({"Type":"NodeTextMark","TextMarkType":"block-ref","TextMarkBlockRefID":"ref","TextMarkTextContent":"link"});
    let formula =
        json!({"Type":"NodeTextMark","TextMarkType":"inline-math","TextMarkInlineMathContent":"x"});
    let marked = json!({"Type":"NodeTextMark","TextMarkType":"code strong","TextMarkTextContent":"A&amp;B","extension":[1,2]});
    let (db, id) = document(json!([
        paragraph("before","outside"),
        {"Type":"NodeParagraph","ID":"a","Properties":{"bookmark":"test"},"Children":[reference,{"Type":"NodeText","Data":"甲\r\n🌱<&","future":true}]},
        {"Type":"NodeHeading","ID":"h","HeadingLevel":3,"Children":[marked]},
        {"Type":"NodeParagraph","ID":"empty"},
        {"Type":"NodeParagraph","ID":"empty2","Children":[]},
        {"Type":"NodeParagraph","ID":"z","Children":[{"Type":"NodeTextMark","TextMarkType":"em","TextMarkTextContent":"&#x1F30D;&#13;&#10;&amp;#47;&lt;"},formula]},
        paragraph("after","after")
    ]));
    let original = db.document(id, 1).unwrap();
    let body = db.get(id).unwrap().body;
    db.edit(id, 1, vec![select(&[1, 1], 2, &[5, 0], 4, "strong")])
        .unwrap();
    let tree = db.document(id, 2).unwrap();
    let blocks = &tree["Children"];
    for index in [0, 3, 4, 6] {
        assert_eq!(blocks[index], original["Children"][index]);
    }
    assert_eq!(blocks[1]["Properties"]["bookmark"], "test");
    assert_eq!(
        blocks[1]["Children"],
        json!([reference,{"Type":"NodeText","Data":"甲\r\n","future":true},{"Type":"NodeTextMark","TextMarkType":"strong","TextMarkTextContent":"🌱&lt;&amp;","future":true}])
    );
    assert_eq!(blocks[2]["HeadingLevel"], 3);
    assert_eq!(blocks[2]["Children"], json!([marked]));
    assert_eq!(
        blocks[5]["Children"],
        json!([
            {"Type":"NodeTextMark","TextMarkType":"em strong","TextMarkTextContent":"&#x1F30D;&#13;&#10;&amp;"},
            {"Type":"NodeTextMark","TextMarkType":"em","TextMarkTextContent":"#47;&lt;"},
            formula
        ])
    );
    let again = |style| select(&[1, 2], 0, &[5, 0], 4, style);
    assert!(matches!(
        db.edit(id, 1, vec![again("strong")]),
        Err(Error::Conflict)
    ));
    db.edit(id, 2, vec![again("strong")]).unwrap();
    let plain = db.document(id, 3).unwrap();
    let blocks = &plain["Children"];
    assert_eq!(blocks[1]["Children"][2]["Data"], "🌱<&");
    assert_eq!(blocks[2]["Children"][0]["TextMarkType"], "code");
    assert_eq!(blocks[5]["Children"][0]["TextMarkType"], "em");
    db.edit(id, 3, vec![again("clear")]).unwrap();
    let cleared = db.document(id, 4).unwrap();
    let blocks = &cleared["Children"];
    assert_eq!(
        blocks[2]["Children"][0],
        json!({"Type":"NodeText","Data":"A&B","extension":[1,2]})
    );
    assert_eq!(blocks[5]["Children"][0]["Data"], "🌍\r\n&");
    assert_eq!(blocks[5]["Children"][1]["TextMarkType"], "em");
    assert_eq!(db.history(id).unwrap().len(), 3);
    db.restore(id, 4, 1).unwrap();
    assert_eq!(db.document(id, 5).unwrap(), original);
    assert_eq!(db.get(id).unwrap().body, body);
}

#[test]
fn nested_selection_preserves_paired_ial_and_ancestor_metadata() {
    let ial = json!({"Type":"NodeKramdownSpanIAL","Data":"{: style=\"color:red;\"}","future":3});
    let nodes = json!([
        {"Type":"NodeParagraph","ID":"a","Children":[{"Type":"NodeText","Data":"ab","Properties":{"style":"color:red;"}},ial]},
        {"Type":"NodeParagraph","ID":"b","Children":[{"Type":"NodeTextMark","TextMarkType":"s","TextMarkTextContent":"cd","Properties":{"style":"color:red;"}},ial]},
        {"Type":"NodeParagraph","ID":"c","Children":[{"Type":"NodeText","Data":"ef","Properties":{"style":"color:red;"}},ial]}
    ]);
    for (container, prefix) in [
        (
            json!({"Type":"NodeBlockquote","ID":"quote","Children":nodes}),
            vec![0],
        ),
        (
            json!({"Type":"NodeList","ID":"list","Children":[{"Type":"NodeListItem","ID":"item","Children":nodes}]}),
            vec![0, 0],
        ),
    ] {
        let (db, id) = document(json!([container]));
        let mut first = prefix.clone();
        first.extend([0, 0]);
        let mut last = prefix.clone();
        last.extend([2, 0]);
        db.edit(id, 1, vec![select(&first, 1, &last, 1, "u")])
            .unwrap();
        let tree = db.document(id, 2).unwrap();
        let mut parent = &tree;
        for i in prefix {
            parent = &parent["Children"][i];
            assert!(parent["Properties"]["updated"].is_string());
        }
        let ps = &parent["Children"];
        for (i, len) in [4, 2, 4].into_iter().enumerate() {
            assert_eq!(ps[i]["ID"], nodes[i]["ID"]);
            assert!(ps[i]["Properties"]["updated"].is_string());
            let parts = ps[i]["Children"].as_array().unwrap();
            assert_eq!(parts.len(), len);
            for pair in parts.as_chunks::<2>().0 {
                assert_eq!(pair[0]["Properties"]["style"], "color:red;");
                assert_eq!(pair[1], ial);
            }
        }
        assert_eq!(ps[0]["Children"][0]["Data"], "a");
        assert_eq!(ps[0]["Children"][2]["TextMarkType"], "u");
        assert_eq!(ps[1]["Children"][0]["TextMarkType"], "s u");
        assert_eq!(ps[2]["Children"][0]["TextMarkType"], "u");
        assert_eq!(ps[2]["Children"][2]["Data"], "f");
    }
}

#[test]
fn edits_before_format_use_new_offsets_and_undo_together() {
    let (db, id) = document(json!([paragraph("a", "x"), paragraph("b", "y")]));
    let before = db.document(id, 1).unwrap();
    let ops = vec![
        text(&[0, 0], "new🍎"),
        text(&[1, 0], "two!"),
        select(&[0, 0], 3, &[1, 0], 3, "mark"),
    ];
    assert_eq!(db.edit(id, 1, ops).unwrap(), 2);
    let tree = db.document(id, 2).unwrap();
    let ps = &tree["Children"];
    assert_eq!(ps[0]["Children"][0]["Data"], "new");
    assert_eq!(ps[0]["Children"][1]["TextMarkTextContent"], "🍎");
    assert_eq!(ps[1]["Children"][0]["TextMarkTextContent"], "two");
    assert_eq!(ps[1]["Children"][1]["Data"], "!");
    assert_eq!(db.history(id).unwrap().len(), 1);
    db.restore(id, 2, 1).unwrap();
    assert_eq!(db.document(id, 3).unwrap(), before);
}

#[test]
fn unsupported_middle_content_rolls_back_prior_text_and_format_edits() {
    let inline = |node: Value| json!({"Type":"NodeParagraph","ID":"mid","Children":[node]});
    for middle in [
        inline(
            json!({"Type":"NodeTextMark","TextMarkType":"strong block-ref","TextMarkBlockRefID":"a","TextMarkTextContent":"anchor"}),
        ),
        inline(
            json!({"Type":"NodeTextMark","TextMarkType":"inline-math","TextMarkInlineMathContent":"x"}),
        ),
        inline(json!({"Type":"NodeImage"})),
        inline(json!({"Type":"NodeKramdownSpanIAL","Data":"{: style=\"color:red;\"}"})),
        inline(json!({"Type":"NodeText","ID":"leaf","Data":"identified"})),
        inline(
            json!({"Type":"NodeTextMark","TextMarkType":"u u","TextMarkTextContent":"duplicated"}),
        ),
        json!({"Type":"NodeTable","ID":"mid","Children":[]}),
        json!({"Type":"NodeMathBlock","ID":"mid","Children":[{"Type":"NodeMathBlockContent","Data":"x"}]}),
        json!({"Type":"NodeBlockquote","ID":"mid","Children":[paragraph("nested","test")]}),
    ] {
        let (db, id) = document(json!([
            paragraph("a", "a"),
            paragraph("b", "b"),
            middle,
            paragraph("z", "z")
        ]));
        let before = db.document(id, 1).unwrap();
        let body = db.get(id).unwrap().body;
        let edits = vec![
            text(&[0, 0], "new"),
            select(&[0, 0], 0, &[1, 0], 1, "code"),
            select(&[1, 0], 0, &[3, 0], 1, "clear"),
        ];
        assert!(
            db.edit(id, 1, edits).is_err(),
            "unexpectedly formatted {middle}"
        );
        assert_eq!(db.document(id, 1).unwrap(), before);
        assert_eq!(db.get(id).unwrap().body, body);
        assert!(db.history(id).unwrap().is_empty());
    }
}

#[test]
fn rejects_invalid_paths_offsets_empty_ranges_and_cross_container_selections() {
    let (db, id) = document(json!([
        paragraph("a","🌱"),
        {"Type":"NodeParagraph","ID":"b","Children":[{"Type":"NodeTextMark","TextMarkType":"strong","TextMarkTextContent":"&#x1F331;"}]},
        {"Type":"NodeBlockquote","ID":"x","Children":[paragraph("p","a"),paragraph("q","b")]},
        {"Type":"NodeBlockquote","ID":"y","Children":[paragraph("r","c"),paragraph("s","d")]}
    ]));
    let before = db.document(id, 1).unwrap();
    let a = &[0, 0];
    let b = &[1, 0];
    for (index, op) in [
        select(a, 1, b, 2, "u"),
        select(a, 0, b, 1, "u"),
        select(a, 0, b, 3, "u"),
        select(a, 2, b, 0, "u"),
        select(a, 0, b, 2, "block-ref"),
        select(a, 0, b, 2, "em strong"),
        select(a, 0, a, 0, "u"),
        select(b, 0, a, 2, "u"),
        select(&[], 0, &[], 1, "s"),
        select(&[0], 0, &[1], 1, "s"),
        select(&[0, 1], 0, b, 2, "s"),
        select(a, 0, &[1, usize::MAX], 2, "s"),
        select(a, 0, &[usize::MAX, 0], 2, "s"),
        select(&[usize::MAX, 0], 0, &[usize::MAX, 0], 2, "s"),
        select(a, 0, &[2, 0, 0], 1, "s"),
        select(&[2, 0, 0], 0, &[3, 1, 0], 1, "s"),
        select(&[2, 0, 0], 0, &[2, 2, 0], 1, "s"),
        select(&[2, 0, 0], 0, &[2, 1, 1], 1, "s"),
    ]
    .into_iter()
    .enumerate()
    {
        assert!(db.edit(id, 1, vec![op]).is_err(), "case {index}");
    }
    assert!(db.history(id).unwrap().is_empty());
    assert_eq!(db.document(id, 1).unwrap(), before);
}

#[test]
fn unselected_endpoints_do_not_participate_in_toggle_or_gain_timestamps() {
    let (db, id) = document(json!([
        paragraph("a","a"),
        {"Type":"NodeParagraph","ID":"b","Children":[{"Type":"NodeTextMark","TextMarkType":"strong","TextMarkTextContent":"only"}]},
        paragraph("c","c")
    ]));
    let before = db.document(id, 1).unwrap();
    db.edit(id, 1, vec![select(&[0, 0], 1, &[2, 0], 0, "strong")])
        .unwrap();
    let tree = db.document(id, 2).unwrap();
    assert_eq!(tree["Children"][0], before["Children"][0]);
    assert_eq!(
        tree["Children"][1]["Children"][0],
        json!({"Type":"NodeText","Data":"only"})
    );
    assert_eq!(tree["Children"][2], before["Children"][2]);
}

#[test]
fn limit_is_inclusive_and_failing_batch_leaves_all_501_paragraphs_intact() {
    let children = (0..501).map(|i| paragraph(&format!("p{i}"), "x")).collect();
    let (db, id) = document(Value::Array(children));
    let before = db.document(id, 1).unwrap();
    let through = |i| select(&[0, 0], 0, &[i, 0], 1, "s");
    assert!(db.edit(id, 1, vec![through(500)]).is_err());
    assert_eq!(db.document(id, 1).unwrap(), before);
    assert!(db.history(id).unwrap().is_empty());
    db.edit(id, 1, vec![through(499)]).unwrap();
    let tree = db.document(id, 2).unwrap();
    for line in &tree["Children"].as_array().unwrap()[..500] {
        assert_eq!(line["Children"][0]["TextMarkType"], "s");
    }
    assert_eq!(tree["Children"][500], before["Children"][500]);
}

#[test]
fn complete_inner_leaves_participate_in_the_global_toggle() {
    let strong = json!({"Type":"NodeTextMark","TextMarkType":"strong","TextMarkTextContent":"a"});
    let (db, id) = document(json!([
        {"Type":"NodeParagraph","ID":"a","Children":[strong,{"Type":"NodeText","Data":"b"}]},
        {"Type":"NodeParagraph","ID":"b","Children":[strong,strong]}
    ]));
    let both = || select(&[0, 0], 0, &[1, 1], 1, "strong");
    db.edit(id, 1, vec![both()]).unwrap();
    let tree = db.document(id, 2).unwrap();
    for i in 0..2 {
        let parts = tree["Children"][i]["Children"].as_array().unwrap();
        assert_eq!(parts.len(), 2);
        assert!(parts.iter().all(|p| p["TextMarkType"] == "strong"));
    }
    db.edit(id, 2, vec![both()]).unwrap();
    let tree = db.document(id, 3).unwrap();
    for i in 0..2 {
        let parts = tree["Children"][i]["Children"].as_array().unwrap();
        assert_eq!(parts.len(), 2);
        assert!(parts.iter().all(|p| p["Type"] == "NodeText"));
    }
}
