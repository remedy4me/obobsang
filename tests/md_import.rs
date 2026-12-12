use obobsang::{Store, md_import::TextFile};

fn file(name: &str, content: &str) -> TextFile {
    TextFile {
        name: name.into(),
        content: content.into(),
    }
}

#[test]
fn markdown_preserves_source_and_generates_native_blocks() {
    let db = Store::open(":memory:").unwrap();
    let source = "\u{feff}# 冬日\r\n\r\n> **粗体** *斜体* ~~删除~~ `test`\r\n\r\n```rust\r\nlet x = 123;\r\n```\r\n";
    let id = db
        .import_text(1, vec![file("日记.2024.MD", source)])
        .unwrap()[0];
    let note = db.get(id).unwrap();
    assert!(!note.imported && note.structured);
    assert_eq!(note.title, "日记.2024");
    assert_eq!(note.revision, 2);
    let root = db.document(id, 2).unwrap();
    assert_eq!(root["Type"], "NodeDocument");
    let blocks = &root["Children"];
    assert_eq!(blocks[0]["HeadingLevel"], 1);
    assert_eq!(blocks[1]["Type"], "NodeBlockquote");
    assert_eq!(blocks[2]["Type"], "NodeCodeBlock");
    assert_eq!(blocks[2]["CodeBlockInfo"], "cnVzdA==");
    let md = db.markdown(id).unwrap();
    assert!(md.contains("> **粗体** *斜体* ~~删除~~ `test`"), "{md}");
    assert!(md.contains("```rust\nlet x = 123;\n```"), "{md}");
    db.restore(id, 2, 1).unwrap();
    let restored = db.get(id).unwrap();
    assert_eq!(restored.body, source);
    assert!(!restored.structured);
}

#[test]
fn nested_tasks_links_and_images_survive_native_export() {
    let db = Store::open(":memory:").unwrap();
    let text = "3. 小节\n   - [x] 已完成\n   - [ ] 待办\n\n[链接](https://example.org) ![图](assets/file.png \"说明\") [关联](siyuan://blocks/20230201150000-abcdefg)";
    let id = db
        .import_text(1, vec![file("计划.markdown", text)])
        .unwrap()[0];
    let md = db.markdown(id).unwrap();
    assert!(md.contains(text), "{md}");
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("workspace");
    db.export_current(1, &output).unwrap();
    let mut other = Store::open(":memory:").unwrap();
    let stats = other.import_workspace(&output).unwrap();
    let imported = other.tree(stats.books[0]).unwrap()[0].id;
    assert_eq!(
        other.document(imported, 1).unwrap(),
        db.document(id, 2).unwrap()
    );
}

#[test]
fn text_is_literal_and_blank_files_stay_editable() {
    let db = Store::open(":memory:").unwrap();
    let ids = db
        .import_text(
            1,
            vec![
                file("plain.txt", "# 不是标题\r\n\r\n**字面**"),
                file("empty.md", ""),
            ],
        )
        .unwrap();
    assert_eq!(ids.len(), 2);
    let root = db.document(ids[0], 2).unwrap();
    assert_eq!(root["Children"][0]["Type"], "NodeParagraph");
    assert_eq!(root["Children"][1]["Children"][0]["Data"], "**字面**");
    assert_eq!(
        db.document(ids[1], 2).unwrap()["Children"][0]["Type"],
        "NodeParagraph"
    );
}

#[test]
fn invalid_files_roll_back_whole_batch() {
    let db = Store::open(":memory:").unwrap();
    for invalid in [
        file("x.md", "x\0y"),
        file("x.sy", "{}"),
        file("a/b.md", "text"),
        file("big.md", &"> ".repeat(80)),
    ] {
        assert!(
            db.import_text(1, vec![file("valid.md", "hello"), invalid])
                .is_err()
        );
        assert!(db.tree(1).unwrap().is_empty());
    }
}

#[test]
fn loose_task_list_retains_checked_status() {
    let db = Store::open(":memory:").unwrap();
    let source = "- [x] 完成\n\n- [ ] 等待";
    let id = db.import_text(1, vec![file("tasks.md", source)]).unwrap()[0];
    let md = db.markdown(id).unwrap();
    assert!(
        md.contains("- [x] 完成") && md.contains("- [ ] 等待"),
        "{md}"
    );
}

#[test]
fn gfm_table_cells_are_native() {
    let db = Store::open(":memory:").unwrap();
    let source = "| A | B | C |\n| :--- | :---: | ---: |\n| 内容 | **粗体** | 42 |";
    let id = db.import_text(1, vec![file("table.md", source)]).unwrap()[0];
    let root = db.document(id, 2).unwrap();
    let table = &root["Children"][0];
    assert_eq!(table["Type"], "NodeTable");
    assert_eq!(table["TableAligns"], serde_json::json!([1, 2, 3]));
    for row in [&table["Children"][0]["Children"][0], &table["Children"][1]] {
        for (col, align) in [1, 2, 3].into_iter().enumerate() {
            assert_eq!(row["Children"][col]["TableCellAlign"], align);
        }
    }
    assert!(!db.get(id).unwrap().body.contains("thead"));
    assert_eq!(
        table["Children"][0]["Children"][0]["Children"][0]["Data"],
        "th"
    );
    assert!(db.markdown(id).unwrap().contains(source));
}
