//! Desktop API driver for tests/av_fields_compat.py. No writes to the source.
use obobsang::{
    Result, Store,
    av::{CellEdit, FieldEdit, Placement},
};
use serde_json::json;
use std::{env, path::PathBuf};
const BOOKS: &str = "20240208155918-uylgwbj";
const AUTHORS: &str = "20240208155809-en6nazm";
const FIRST: &str = "20240208155931-cr0e00b";
const LIU: &str = "20240208155900-dsz2mbr";
const GENRE: &str = "20240208160021-bpcl3hm";
const NATIVE: &str = "20261212123456-native1";

fn main() -> Result<()> {
    let mut args = env::args_os().skip(1).map(PathBuf::from);
    let source = args.next().unwrap();
    let export = args.next().unwrap();
    let mut db = Store::open(":memory:")?;
    let book = db.import_workspace(&source)?.books[0];
    let files = db.resources(book)?;
    let file = |name: &str| {
        files
            .iter()
            .find(|r| r.path == format!("storage/av/{name}.json"))
            .unwrap()
            .id
    };
    let books = file(BOOKS);
    let authors = file(AUTHORS);
    let initial = db.table(books)?;
    assert!(
        initial
            .fields
            .iter()
            .any(|f| f.id == NATIVE && f.name == "原版字段" && f.hidden)
    );
    let view = initial.view;
    let gallery = &initial.galleries[0].id;
    let av = db.table(authors)?.view;
    let make = |file, view: &str, edit| -> Result<String> {
        Ok(db
            .edit_table_fields(file, db.table(file)?.revision, view, edit)?
            .unwrap())
    };
    let mut cols = json!({});
    for kind in [
        "number", "date", "text", "mSelect", "select", "url", "email", "phone", "checkbox",
    ] {
        let id = make(
            books,
            &view,
            FieldEdit::Create {
                name: format!("字段 {kind}"),
                kind: kind.into(),
            },
        )?;
        cols[kind] = json!(id);
    }
    let number = cols["number"].as_str().unwrap().to_string();
    let g = db.gallery_view(books, gallery)?;
    let mut layout: Vec<_> = g
        .fields
        .into_iter()
        .map(|f| Placement {
            id: f.id,
            name: f.name,
            hidden: f.hidden,
        })
        .collect();
    let mut place = layout.remove(layout.iter().position(|f| f.id == number).unwrap());
    place.name = "实付金额".into();
    place.hidden = true;
    let index = layout.iter().position(|f| f.id == GENRE).unwrap() + 1;
    layout.insert(index, place);
    db.edit_table_fields(
        books,
        g.revision,
        gallery,
        FieldEdit::Layout { fields: layout },
    )?;
    let rev = db.table(books)?.revision;
    let rel = make(
        authors,
        &av,
        FieldEdit::Relation {
            name: "推荐".into(),
            target: BOOKS.into(),
            target_revision: rev,
            back_name: Some("推荐人".into()),
        },
    )?;
    let target = db
        .field_targets(authors, db.table(authors)?.revision, Some(&rel))?
        .remove(0);
    assert_eq!(target.id, BOOKS);
    let reverse = db
        .table(books)?
        .fields
        .into_iter()
        .find(|v| v.name == "推荐人")
        .unwrap()
        .id;
    let sum = make(
        authors,
        &av,
        FieldEdit::Rollup {
            name: "总金额".into(),
            relation: rel.clone(),
            target_revision: target.revision,
            column: number.clone(),
            operator: "Sum".into(),
        },
    )?;
    db.export_current(book, &export.join("schema"))?;
    db.save_table(
        books,
        target.revision,
        [
            ("number", "21.75"),
            ("checkbox", "true"),
            ("text", "中文 & <原值>"),
        ]
        .into_iter()
        .map(|(col, v)| CellEdit {
            column: cols[col].as_str().unwrap().into(),
            row: FIRST.into(),
            text: v.into(),
        })
        .collect(),
    )?;
    let info = db.table(authors)?;
    db.set_table_relation(
        authors,
        info.revision,
        &rel,
        LIU,
        db.table(books)?.revision,
        vec![FIRST.into()],
    )?;
    let updated = db.table(authors)?;
    let i = updated.columns.iter().position(|c| c.id == sum).unwrap();
    let total = &updated.rows.iter().find(|r| r.id == LIU).unwrap().cells[i].text;
    assert_eq!(total, "21.75");
    db.export_current(book, &export.join("values"))?;
    db.export_snapshot(book, &export.join("snapshot"))?;
    println!(
        "{}",
        json!({"columns":cols,"relation":rel,"back":reverse,"rollup":sum,"total":total})
    );
    Ok(())
}
