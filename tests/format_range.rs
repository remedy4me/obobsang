use obobsang::{Error, Store, blocks::Edit};
use serde_json::{Value, json};

fn doc(children: Value) -> (Store, i64) {
    let mut store = Store::open(":memory:").unwrap();
    let raw = json!({"Type":"NodeDocument","ID":"root","Spec":"2","Properties":{"title":"format"},"Children":children});
    let id = store.import(1, vec![raw.to_string()]).unwrap()[0];
    (store, id)
}

fn paragraph(nodes: Value) -> (Store, i64) {
    doc(
        json!([{"Type":"NodeParagraph","ID":"p","Properties":{"bookmark":"keep"},"Children":nodes}]),
    )
}

fn range(
    parent: &[usize],
    (first, start): (usize, usize),
    (last, end): (usize, usize),
    style: &str,
) -> Edit {
    Edit::FormatRange {
        parent: parent.to_vec(),
        first,
        start,
        last,
        end,
        style: style.into(),
    }
}

#[test]
fn mixed_styles_fill_then_toggle_off_and_clear_with_history() {
    let marked = json!({"Type":"NodeTextMark","TextMarkType":"strong em","TextMarkTextContent":"A&amp;B","metadata":{"vendor":[1,2]}});
    let (store, id) = paragraph(json!([
        {"Type":"NodeText","Data":"甲🌱<\"&","future":true},
        marked,
        {"Type":"NodeTextMark","TextMarkType":"em","TextMarkTextContent":"&#x1F30D;&lt;乙"},
        {"Type":"NodeText","Data":"after"}
    ]));
    let original = store.document(id, 1).unwrap();
    let body = store.get(id).unwrap().body;
    let rev = store
        .edit(id, 1, vec![range(&[0], (0, 1), (2, 3), "strong")])
        .unwrap();
    let root = store.document(id, rev).unwrap();
    let p = &root["Children"][0];
    assert_eq!(p["ID"], "p");
    assert_eq!(p["Properties"]["bookmark"], "keep");
    let parts = &p["Children"];
    assert_eq!(
        parts[0],
        json!({"Type":"NodeText","Data":"甲","future":true})
    );
    assert_eq!(
        parts[1],
        json!({"Type":"NodeTextMark","TextMarkType":"strong","TextMarkTextContent":"🌱&lt;&quot;&amp;","future":true})
    );
    assert_eq!(parts[2], marked);
    assert_eq!(parts[3]["TextMarkType"], "em strong");
    assert_eq!(parts[3]["TextMarkTextContent"], "&#x1F30D;&lt;");
    assert_eq!(parts[4]["TextMarkTextContent"], "乙");
    assert_eq!(parts[5], original["Children"][0]["Children"][3]);
    assert!(matches!(
        store.edit(id, 1, vec![range(&[0], (0, 0), (1, 2), "s")]),
        Err(Error::Conflict)
    ));
    store
        .edit(id, 2, vec![range(&[0], (1, 0), (3, 3), "strong")])
        .unwrap();
    let root = store.document(id, 3).unwrap();
    let parts = &root["Children"][0]["Children"];
    assert_eq!(parts[1]["Data"], "🌱<\"&");
    assert_eq!(parts[2]["TextMarkType"], "em");
    assert_eq!(parts[3]["TextMarkType"], "em");
    store
        .edit(id, 3, vec![range(&[0], (1, 0), (4, 1), "clear")])
        .unwrap();
    let root = store.document(id, 4).unwrap();
    let parts = &root["Children"][0]["Children"];
    assert_eq!(
        parts[2],
        json!({"Type":"NodeText","Data":"A&B","metadata":{"vendor":[1,2]}})
    );
    assert_eq!(parts[3]["Data"], "🌍<");
    assert_eq!(parts[4]["Data"], "乙");
    assert_eq!(store.history(id).unwrap().len(), 3);
    store.restore(id, 4, 1).unwrap();
    assert_eq!(store.document(id, 5).unwrap(), original);
    assert_eq!(store.get(id).unwrap().body, body);
}

#[test]
fn nested_heading_uses_visible_utf16_offsets_and_preserves_native_line_breaks() {
    let (store, id) = doc(json!([{"Type":"NodeBlockquote","ID":"b","Children":[
        {"Type":"NodeHeading","HeadingLevel":2,"ID":"h","Children":[
            {"Type":"NodeText","Data":"甲\r\n🍎"},
            {"Type":"NodeTextMark","TextMarkType":"code","TextMarkTextContent":"A&amp;#47;&#13;&#10;B"}
        ]}
    ]}]));
    store
        .edit(id, 1, vec![range(&[0, 0], (0, 2), (1, 7), "u")])
        .unwrap();
    let root = store.document(id, 2).unwrap();
    let outer = &root["Children"][0];
    let heading = &outer["Children"][0];
    for node in [outer, heading] {
        assert!(node["Properties"]["updated"].is_string());
    }
    assert_eq!(heading["HeadingLevel"], 2);
    let parts = &heading["Children"];
    assert_eq!(parts[0]["Data"], "甲\r\n");
    assert_eq!(parts[1]["TextMarkTextContent"], "🍎");
    assert_eq!(parts[2]["TextMarkTextContent"], "A&amp;#47;&#13;&#10;");
    assert_eq!(parts[2]["TextMarkType"], "code u");
    assert_eq!(parts[3]["TextMarkTextContent"], "B");
    store
        .edit(id, 2, vec![range(&[0, 0], (2, 0), (2, 7), "clear")])
        .unwrap();
    assert_eq!(
        store.document(id, 3).unwrap()["Children"][0]["Children"][0]["Children"][2]["Data"],
        "A&#47;\r\n"
    );
}

#[test]
fn split_carries_paired_ial_and_attributes_on_every_piece() {
    let left = json!({"Type":"NodeKramdownSpanIAL","Data":"{: style=\"color:red;\"}","future":12});
    let right = json!({"Type":"NodeKramdownSpanIAL","Data":"{: custom-x=\"value\"}"});
    let (store, id) = paragraph(json!([
        {"Type":"NodeTextMark","TextMarkType":"strong","TextMarkTextContent":"AB","Properties":{"style":"color:red;"}}, left,
        {"Type":"NodeText","Data":"CD","Properties":{"custom-x":"value"}}, right,
        {"Type":"NodeText","Data":"tail"}
    ]));
    store
        .edit(id, 1, vec![range(&[0], (0, 1), (2, 1), "em")])
        .unwrap();
    let root = store.document(id, 2).unwrap();
    let parts = &root["Children"][0]["Children"];
    for i in [0, 2] {
        assert_eq!(parts[i]["Properties"]["style"], "color:red;");
        assert_eq!(parts[i + 1], left);
    }
    for i in [4, 6] {
        assert_eq!(parts[i]["Properties"]["custom-x"], "value");
        assert_eq!(parts[i + 1], right);
    }
    assert_eq!(parts[0]["TextMarkType"], "strong");
    assert_eq!(parts[2]["TextMarkType"], "strong em");
    assert_eq!(parts[4]["TextMarkType"], "em");
    assert_eq!(parts[6]["Data"], "D");
    assert_eq!(parts[8]["Data"], "tail");
}

#[test]
fn invalid_offsets_and_unsupported_leaves_roll_back_the_batch() {
    let (store, id) = paragraph(json!([
        {"Type":"NodeText","Data":"🌱"},
        {"Type":"NodeTextMark","TextMarkType":"em","TextMarkTextContent":"&#x1F331;"}
    ]));
    let before = store.document(id, 1).unwrap();
    for op in [
        range(&[0], (0, 1), (1, 2), "strong"),
        range(&[0], (0, 0), (1, 1), "strong"),
        range(&[0], (0, 0), (1, 3), "strong"),
        range(&[0], (0, 2), (1, 0), "strong"),
        range(&[0], (1, 2), (1, 0), "strong"),
        range(&[0], (1, 0), (0, 2), "strong"),
        range(&[0], (0, 0), (usize::MAX, 2), "em"),
        range(&[0], (0, 0), (1, 2), "block-ref"),
        range(&[], (0, 0), (1, 2), "em"),
        range(&[0, 0], (0, 0), (1, 2), "em"),
    ] {
        assert!(store.edit(id, 1, vec![op]).is_err());
    }
    assert_eq!(store.document(id, 1).unwrap(), before);
    assert!(store.history(id).unwrap().is_empty());
    for node in [
        json!({"Type":"NodeTextMark","TextMarkType":"strong block-ref","TextMarkTextContent":"ref","TextMarkBlockRefID":"target"}),
        json!({"Type":"NodeTextMark","TextMarkType":"tag","TextMarkTextContent":"tag"}),
        json!({"Type":"NodeTextMark","TextMarkType":"inline-math","TextMarkInlineMathContent":"x"}),
        json!({"Type":"NodeTextMark","TextMarkType":"strong","TextMarkTextContent":"stray","TextMarkAHref":"URL"}),
        json!({"Type":"NodeKramdownSpanIAL","Data":"{: style=\"x\"}"}),
        json!({"Type":"NodeText","ID":"block","Data":"id"}),
        json!({"Type":"NodeText","Properties":{"id":"block"},"Data":"id"}),
        json!({"Type":"NodeImage"}),
        json!({"Type":"NodeSoftBreak"}),
    ] {
        let (store, id) =
            paragraph(json!([{"Type":"NodeText","Data":"a"},node,{"Type":"NodeText","Data":"b"}]));
        let before = store.document(id, 1).unwrap();
        assert!(
            store
                .edit(
                    id,
                    1,
                    vec![
                        Edit::Text {
                            path: vec![0, 0],
                            text: "changed".into()
                        },
                        range(&[0], (0, 0), (2, 1), "clear")
                    ]
                )
                .is_err()
        );
        assert_eq!(store.document(id, 1).unwrap(), before);
        assert!(store.history(id).unwrap().is_empty());
    }
}

#[test]
fn single_fragment_api_still_handles_plain_cells_but_ranges_do_not() {
    let (store, id) = doc(
        json!([{"Type":"NodeTable","Children":[{"Type":"NodeTableRow","Children":[
            {"Type":"NodeTableCell","Children":[{"Type":"NodeTextMark","TextMarkType":"code","TextMarkTextContent":"&lt;a&gt;"}]}
        ]}]}]),
    );
    assert!(
        store
            .edit(id, 1, vec![range(&[0, 0, 0], (0, 0), (0, 1), "clear")])
            .is_err()
    );
    store
        .edit(
            id,
            1,
            vec![Edit::Format {
                path: vec![0, 0, 0, 0],
                start: 0,
                end: 1,
                style: "clear".into(),
            }],
        )
        .unwrap();
    let root = store.document(id, 2).unwrap();
    let pieces = &root["Children"][0]["Children"][0]["Children"][0]["Children"];
    assert_eq!(pieces[0]["Data"], "<");
    assert_eq!(pieces[1]["TextMarkTextContent"], "a&gt;");
}

#[test]
fn empty_edges_and_empty_inline_nodes_do_not_change_the_toggle_decision() {
    let untouched = json!({"Type":"NodeText","Properties":{"custom-lock":"empty"}});
    let (store, id) = paragraph(json!([
        {"Type":"NodeText","Data":"a"},untouched,
        {"Type":"NodeTextMark","TextMarkType":"mark","TextMarkTextContent":"B"},
        {"Type":"NodeText","Data":"c"}
    ]));
    store
        .edit(id, 1, vec![range(&[0], (0, 1), (3, 0), "mark")])
        .unwrap();
    let root = store.document(id, 2).unwrap();
    let pieces = &root["Children"][0]["Children"];
    assert_eq!(pieces[1], untouched);
    assert_eq!(pieces[2], json!({"Type":"NodeText","Data":"B"}));
    assert_eq!(pieces[0]["Data"], "a");
    assert_eq!(pieces[3]["Data"], "c");
}
