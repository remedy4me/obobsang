use obobsang::{Draft, Store, blocks::Edit};
use serde_json::{Value, json};

fn export(nodes: Value) -> String {
    let mut db = Store::open(":memory:").unwrap();
    let raw=json!({"Type":"NodeDocument","ID":"20240101000000-abcdefg","Spec":"2","Properties":{"title":"标题"},"Children":nodes}).to_string();
    let id = db.import(1, vec![raw.clone()]).unwrap()[0];
    let result = db.markdown(id).unwrap();
    assert_eq!(db.original(id).unwrap(), raw);
    assert_eq!(db.get(id).unwrap().revision, 1);
    result
}

#[test]
fn plain_source_and_current_edits() {
    let db = Store::open(":memory:").unwrap();
    let id = db
        .create(
            1,
            Draft {
                title: "笔记".into(),
                body: "[text](url)\n\n**bold**".into(),
            },
        )
        .unwrap();
    assert_eq!(
        db.markdown(id).unwrap(),
        "# 笔记\n\n[text](url)\n\n**bold**"
    );
    assert!(!db.get(id).unwrap().structured);
    db.edit(
        id,
        1,
        vec![
            Edit::Text {
                path: vec![0, 0],
                text: "甲乙丙".into(),
            },
            Edit::Heading { index: 0, level: 3 },
            Edit::Format {
                path: vec![0, 0],
                start: 0,
                end: 2,
                style: "strong".into(),
            },
            Edit::Tag {
                index: 0,
                label: "标签".into(),
            },
            Edit::Reference {
                index: 0,
                target: "some-id".into(),
                label: "下篇".into(),
            },
        ],
    )
    .unwrap();
    let md = db.markdown(id).unwrap();
    assert!(
        md.contains("### **甲乙**丙#标签#[下篇](siyuan://blocks/some-id)"),
        "{md}"
    );
    assert_eq!(db.get(id).unwrap().revision, 2);
}

#[test]
fn links_images_and_styles() {
    let md = export(json!([{"Type":"NodeParagraph","Children":[
      {"Type":"NodeTextMark","TextMarkType":"strong code","TextMarkTextContent":"a`b"},
      {"Type":"NodeTextMark","TextMarkType":"a","TextMarkTextContent":"网站","TextMarkAHref":"https://example.org/a (1)"},
      {"Type":"NodeImage","Data":"span","Children":[{"Type":"NodeLinkText","Data":"图"},{"Type":"NodeLinkDest","Data":"assets/a.png"},{"Type":"NodeLinkTitle","Data":"示例"}]},
      {"Type":"NodeTextMark","TextMarkType":"a","TextMarkTextContent":"无效","TextMarkAHref":"javascript:alert(1)"},
      {"Type":"NodeTextMark","TextMarkType":"inline-math","TextMarkInlineMathContent":"a^2"}
    ]}]));
    assert_eq!(
        md,
        "# 标题\n\n**``a`b``**[网站](https://example.org/a%20%281%29)![图](assets/a.png \"示例\")无效$a^2$"
    );
}

#[test]
fn nested_lists_quotes_and_fences() {
    let md = export(json!([
      {"Type":"NodeList","ListData":{"Typ":1},"Children":[
        {"Type":"NodeListItem","ListData":{"Num":3},"Children":[
          {"Type":"NodeParagraph","Children":[{"Type":"NodeText","Data":"标题行"}]},
          {"Type":"NodeList","ListData":{"Typ":3},"Children":[
            {"Type":"NodeListItem","Children":[
              {"Type":"NodeTaskListItemMarker","TaskListItemChecked":true},
              {"Type":"NodeParagraph","Children":[{"Type":"NodeText","Data":"已完成"}]}
            ]}
          ]}
        ]}
      ]},
      {"Type":"NodeBlockquote","Children":[{"Type":"NodeBlockquoteMarker","Data":">"},{"Type":"NodeParagraph","Children":[{"Type":"NodeText","Data":"甲\n乙"}]}]},
      {"Type":"NodeCodeBlock","CodeBlockInfo":"anM=","Children":[{"Type":"NodeCodeBlockCode","Data":"let x = '```';\n"}]}
    ]));
    assert_eq!(
        md,
        "# 标题\n\n3. 标题行\n   - [x] 已完成\n\n> 甲\n> 乙\n\n````js\nlet x = '```';\n````"
    );
}

#[test]
fn table_cell_data_is_not_inserted_as_html() {
    let md = export(json!([{"Type":"NodeTable","TableAligns":[2],"Children":[
      {"Type":"NodeTableHead","Data":"thead","Children":[{"Type":"NodeTableRow","Data":"tr","Children":[{"Type":"NodeTableCell","Data":"th","Children":[{"Type":"NodeText","Data":"A|B"}]}]}]},
      {"Type":"NodeTableRow","Children":[{"Type":"NodeTableCell","Data":"td","Children":[{"Type":"NodeText","Data":"<iframe>"}]}]}
    ]}]));
    assert_eq!(md, "# 标题\n\n| A\\|B |\n| :---: |\n| &lt;iframe> |");
}

#[test]
#[ignore = "requires the reference SiYuan app/guide directory"]
fn reference_guides() {
    let mut db = Store::open(":memory:").unwrap();
    let guide = std::fs::canonicalize("../siyuanVIP/app/guide").unwrap();
    let report = db.import_workspace(&guide).unwrap();
    let mut count = 0;
    let mut content = String::new();
    for book in report.books {
        for note in db.tree(book).unwrap() {
            let md = db.markdown(note.id).unwrap();
            assert!(md.starts_with("# "));
            content.push_str(&md);
            count += 1;
        }
    }
    assert_eq!(count, 434);
    for needle in [
        "siyuan://blocks/",
        "![image](assets/",
        "```js\n",
        "- [x] ",
        "| ---",
        "<kbd>",
    ] {
        assert!(content.contains(needle), "missing {needle}");
    }
}
