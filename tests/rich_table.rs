use obobsang::rich_table::{check_edit, source, validate, validate_tree};
use serde_json::{Value, json};

const CELL: &str = "/Children/0/Children/0/Children/0";

fn fixture(content: &str) -> Value {
    json!({"Type":"NodeDocument","ID":"20261025000000-table01","Spec":"4","Properties":{"title":"表格"},"Children":[
        {"Type":"NodeTable","ID":"20261025000002-table03","Properties":{"custom-sy-table-rich":"1"},"Children":[
            {"Type":"NodeTableRow","Children":[
                {"Type":"NodeTableCell","TableCellRich":{"spec":1,"format":"kramdown","content":content},
                 "Children":[{"Type":"NodeText","Data":"投影"}]},
                {"Type":"NodeTableCell","Children":[{"Type":"NodeText","Data":"相邻"}]}
            ]}
        ]},
        {"Type":"NodeParagraph","ID":"20261025000001-table02","Children":[{"Type":"NodeText","Data":"正文"}]}
    ]})
}

#[test]
fn source_preserves_kramdown_in_rows_and_headers() {
    // Based on treenode/table_cell_rich_test.go and av/table_cell_rich_test.go.
    for content in [
        "",
        "- **第一项**\n- 第二项\n\n> 引用\n\n```go\na | b\nc\n```\n\n$$\nx^2\n$$",
        "- [ ] open\n- [x] done\n\n![image](assets/image.png) ((20240101000000-abcdefg 'reference'))",
        r#"<span data-type="text" style="color: var(--b3-font-color1);">styled</span>"#,
        "  \r\n```text\n| a |\n| --- |\n| b |\n```\r\n",
    ] {
        let mut doc = fixture(content);
        validate(&format!("\u{feff}{doc}"), &doc).unwrap();
        assert_eq!(source(doc.pointer(CELL).unwrap()), Some(content));
        let rows = doc["Children"][0]["Children"].take();
        doc["Children"][0]["Children"] = json!([{"Type":"NodeTableHead","Children":rows}]);
        for spec in ["4", "5", "6", "7"] {
            doc["Spec"] = json!(spec);
            validate_tree(&doc).unwrap();
        }
    }
}

#[test]
fn rejects_unsupported_or_misplaced_sources() {
    for content in [
        "before\0after",
        "| h |\n|---|\n| nested |",
        "```mermaid\na --> b\n```",
        "<script>bad()</script>",
        "[link](javascript:bad())",
    ] {
        assert!(validate_tree(&fixture(content)).is_err(), "{content}");
    }
    for value in [
        json!(null),
        json!({}),
        json!({"spec":2,"format":"kramdown","content":"source"}),
        json!({"spec":1,"format":"html","content":"source"}),
        json!({"spec":1,"format":"kramdown","content":null}),
        json!({"spec":1,"format":"kramdown","content":"source","extra":true}),
    ] {
        let mut doc = fixture("source");
        doc.pointer_mut(CELL).unwrap()["TableCellRich"] = value;
        assert!(validate_tree(&doc).is_err());
    }
    for (path, value) in [
        ("/Spec", "3"),
        ("/Children/0/Type", "NodeParagraph"),
        ("/Children/0/Children/0/Type", "NodeTableHead"),
        ("/Children/0/Children/0/Children/0/Type", "NodeText"),
        (
            "/Children/0/Children/0/Children/0/Children/0/Type",
            "NodeParagraph",
        ),
    ] {
        let mut doc = fixture("a");
        *doc.pointer_mut(path).unwrap() = json!(value);
        assert!(validate_tree(&doc).is_err(), "{path}");
    }
}

#[test]
fn rejects_shadowed_json_keys_including_escaped_fields() {
    let raw = fixture("good").to_string();
    for broken in [
        raw.replace(r#""Data":"投影""#, r#""Data":"bad","Data":"投影""#),
        raw.replace(
            r#""content":"good""#,
            r#""con\u0074ent":"bad","content":"good""#,
        ),
        raw.replace(
            r#""TableCellRich":"#,
            r#""TableCellRich":null,"TableCellRich":"#,
        ),
        raw.replace(
            r#""TableCellRich":"#,
            r#""tableCellRich":null,"TableCellRich":"#,
        ),
        raw.replacen(r#""Children":"#, r#""Children":[],"Children":"#, 1),
        raw.replace(r#""spec":1"#, r#""spec":2,"spec":1"#),
    ] {
        let root = serde_json::from_str(&broken).unwrap();
        assert!(validate(&broken, &root).is_err(), "{broken}");
    }
}

#[test]
fn source_and_projection_are_locked_relative_to_the_table() {
    let original = fixture("source");
    let mut moved = original.clone();
    moved["Children"][0]["Children"][0]["Children"][1]["Children"][0]["Data"] = json!("修改相邻");
    moved["Children"][1]["Children"][0]["Data"] = json!("修改正文");
    moved["Children"].as_array_mut().unwrap().swap(0, 1);
    check_edit(&original, &moved).unwrap();
    for field in [
        "/Children/0/Data",
        "/TableCellRich/content",
        "/Children",
        "/TableCellRich",
    ] {
        let mut updated = original.clone();
        *updated
            .pointer_mut(CELL)
            .unwrap()
            .pointer_mut(field)
            .unwrap() = json!("变更");
        assert!(check_edit(&original, &updated).is_err());
    }
    let mut removed = original.clone();
    removed["Children"].as_array_mut().unwrap().remove(0);
    assert!(check_edit(&original, &removed).is_err());
    assert!(check_edit(&removed, &original).is_err());
}

#[test]
fn edits_to_other_blocks_survive_without_rewriting_source_or_projection() {
    use obobsang::{Store, blocks::Edit};
    let mut db = Store::open(":memory:").unwrap();
    let doc = fixture("投影");
    let id = db.import(1, vec![doc.to_string()]).unwrap()[0];
    let change = |path| Edit::Text {
        path,
        text: "新正文".into(),
    };
    let rev = db.edit(id, 1, vec![change(vec![1, 0])]).unwrap();
    let updated = db.document(id, rev).unwrap();
    assert_eq!(updated["Children"][0], doc["Children"][0]);
    assert_eq!(updated["Children"][1]["Children"][0]["Data"], "新正文");
    assert!(db.edit(id, rev, vec![change(vec![0, 0, 0, 0])]).is_err());
    assert!(db.edit(id, rev, vec![Edit::Delete { index: 0 }]).is_err());
    assert_eq!(db.document(id, rev).unwrap(), updated);
    assert_eq!(db.history(id).unwrap().len(), 1);
}
