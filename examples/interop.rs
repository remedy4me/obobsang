use obobsang::{Draft, Store, blocks::Edit, table_edit::TableEdit};
use std::path::PathBuf;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = PathBuf::from(std::env::args_os().nth(1).expect("empty destination"));
    let guide = std::env::args_os().nth(2);
    let mut db = Store::open(":memory:")?;
    let book = if let Some(dir) = guide {
        let books = db.import_workspace(&std::fs::canonicalize(dir)?)?.books;
        let mut count = 0;
        for &b in &books {
            for file in db.resources(b)? {
                if !file.path.contains("storage/av/") {
                    continue;
                }
                let t = db.table(file.id)?;
                count += 1;
                if file.path.ends_with("20240208155809-en6nazm.json") {
                    let row = t.rows.iter().find(|r| r.cells[0].text == "刘慈欣").unwrap();
                    assert!(row.cells[1].text.contains("三体"));
                    assert_eq!(row.cells[2].text, "2");
                    db.save_table(
                        file.id,
                        t.revision,
                        vec![obobsang::av::CellEdit {
                            column: t.columns[0].id.clone(),
                            row: row.id.clone(),
                            text: "obobsang-author".into(),
                        }],
                    )?;
                    db.add_table_row(file.id, t.revision + 1, "obobsang-new-author")?;
                    let view = db.add_table_view(file.id, t.revision + 2, "obobsang-new-view")?;
                    db.rename_table_view(file.id, t.revision + 3, &view, "obobsang-renamed-view")?;
                    assert_eq!(db.table_view(file.id, &view)?.rows.len(), 3);
                }
            }
        }
        assert_eq!(count, 20);
        books[0]
    } else {
        1
    };
    let parent = db.create(
        book,
        Draft {
            title: "obobsang-parent".into(),
            body: "obobsang-heading".into(),
        },
    )?;
    db.edit(parent, 1, vec![Edit::Heading { index: 0, level: 2 }])?;
    let target = db.document(parent, 2)?["Children"][0]["ID"]
        .as_str()
        .unwrap()
        .to_owned();
    let child = db.create(
        book,
        Draft {
            title: "obobsang-child".into(),
            body: "obobsang-body".into(),
        },
    )?;
    db.move_note(child, 1, Some(parent), book)?;
    db.edit(
        child,
        2,
        vec![Edit::Reference {
            index: 0,
            target: target.clone(),
            label: "obobsang-anchor".into(),
        }],
    )?;
    let daily = db.daily(book, "2024-02-29")?;
    let revision = db.edit(
        daily,
        db.get(daily)?.revision,
        vec![
            Edit::Text {
                path: vec![0, 0],
                text: "bold text ".into(),
            },
            Edit::Format {
                path: vec![0, 0],
                start: 0,
                end: 4,
                style: "strong".into(),
            },
            Edit::Tag {
                index: 0,
                label: "obobsang-tag".into(),
            },
            Edit::Bookmark {
                index: None,
                label: "obobsang-mark".into(),
            },
        ],
    )?;
    let attrs = db.attributes(daily, revision)?;
    let revision = db.save_attributes(
        daily,
        revision,
        vec![obobsang::attributes::AttributePatch {
            block: attrs[0].block.clone(),
            values: [
                ("alias".into(), Some("first,second".into())),
                ("custom-state".into(), Some("ready".into())),
            ]
            .into(),
        }],
    )?;
    let markdown = db.import_text(book,vec![obobsang::md_import::TextFile{
        name:"obobsang-import.md".into(),
        content:format!("## native-heading\n\n> **native-bold**\n\n- [x] native-task\n- [ ] native-open\n\n[anchor](siyuan://blocks/{target}) [site](https://example.org/)\n\n```rust\nlet x = 42;\n```\n\n| left | right |\n| :--- | ---: |\n| native-cell | 123 |\n| obsolete | 999 |\n"),
    }])?[0];
    let md_revision = db.get(markdown)?.revision;
    let doc = db.document(markdown, md_revision)?;
    let markdown_id = doc["ID"].clone();
    let tasks = doc["Children"]
        .as_array()
        .unwrap()
        .iter()
        .find(|block| block["Type"] == "NodeList")
        .unwrap();
    let task = |index: usize, checked| Edit::ToggleTask {
        block: tasks["Children"][index]["ID"].as_str().unwrap().to_string(),
        checked,
    };
    let index = doc["Children"]
        .as_array()
        .unwrap()
        .iter()
        .position(|block| block["Type"] == "NodeTable")
        .unwrap();
    let table_id = &doc["Children"][index]["ID"];
    let cell = |row, column, text: &str| TableEdit::Cell {
        index,
        row,
        column,
        text: text.into(),
    };
    let mut edits = vec![task(0, false), task(1, true)];
    edits.extend(
        [
            cell(0, 0, "名称"),
            cell(1, 1, "456"),
            TableEdit::Align {
                index,
                column: 0,
                align: 2,
            },
            TableEdit::InsertRow { index, row: 1 },
            cell(1, 0, "新条目"),
            cell(1, 1, "42"),
            TableEdit::DeleteRow { index, row: 3 },
            TableEdit::Create {
                index,
                rows: 1,
                columns: 2,
            },
            TableEdit::InsertColumn { index, column: 2 },
            cell(1, 2, "新增列"),
            TableEdit::DeleteColumn { index, column: 1 },
        ]
        .into_iter()
        .map(|edit| Edit::Table { edit }),
    );
    let edited = db.edit(markdown, md_revision, edits)?;
    let created_id = db.document(markdown, edited)?["Children"][index]["ID"].clone();
    let titled = db.create(
        book,
        Draft {
            title: "计划 / A & B <测试>".into(),
            body: "检查文档标题与路径".into(),
        },
    )?;
    let titled_id = db.document(titled, 1)?["ID"].clone();
    let daily_id = db.document(daily, revision)?["ID"].clone();
    db.export_current(book, &root)?;
    println!(
        "{}",
        serde_json::json!({"titled":titled_id,"markdown":markdown_id,"table":table_id,"created_table":created_id,"daily":daily_id,"parent":db.document(parent,2)?["ID"],"child":db.document(child,3)?["ID"],"target":target})
    );
    Ok(())
}
