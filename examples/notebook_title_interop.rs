//! Companion to tests/notebook_title_compat.py. All three inputs are disposable.
use obobsang::{Draft, Store, title_edit::TitleEdit};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const BOX: &str = "20210808180117-czj9bvb";

fn open(path: &Path) -> Result<(Store, i64, i64)> {
    let mut db = Store::open(":memory:")?;
    let report = db.import_workspace(path)?;
    let [book] = report.books[..] else {
        return Err("expected one notebook".into());
    };
    let note = db.ensure_notebook_document(book)?;
    let initial = db.get(note)?;
    assert_eq!(db.ensure_notebook_document(book)?, note);
    assert_eq!(db.get(note)?.revision, initial.revision);
    assert_eq!(db.tree(book)?.len(), report.notes.max(1));
    assert!(db.history(note)?.is_empty());
    Ok((db, book, note))
}

fn export(db: &Store, note: i64, revision: i64, destination: &Path) -> Result<Value> {
    let n = db.get(note)?;
    assert_eq!(n.revision, revision);
    assert!(n.notebook_document);
    let root = db.document(note, revision)?;
    assert_eq!(root["ID"], BOX);
    assert_eq!(root["Properties"]["custom-hidden"], "true");
    let book = db
        .books()?
        .into_iter()
        .find(|b| b.id == n.book)
        .ok_or("missing book")?;
    assert_eq!(
        book.name,
        if n.title.is_empty() {
            "未命名文档"
        } else {
            &n.title
        }
    );
    let entry = db
        .tree(n.book)?
        .into_iter()
        .find(|e| e.id == note)
        .ok_or("missing root")?;
    assert_eq!(entry.parent, None);
    assert_eq!(entry.title, n.title);
    let title = db.api("/api/block/getDocTitle", &json!({"id":BOX}));
    assert_eq!(title["code"], 0);
    assert_eq!(title["data"]["text"], n.title);
    db.export_current(n.book, destination)?;
    Ok(
        json!({"id":BOX, "name":book.name,"title":n.title, "revision":revision,
        "format":title["data"]["format"],"links":db.links(note)?.len()}),
    )
}

fn part(index: Option<usize>, text: &str, style: &str) -> TitleEdit {
    TitleEdit {
        index,
        text: text.to_owned(),
        styles: style.split_whitespace().map(str::to_owned).collect(),
    }
}

fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let input = PathBuf::from(args.next().ok_or("missing input")?);
    let output = PathBuf::from(args.next().ok_or("missing output")?);
    let mut result = json!({});

    let (mut db, book, note) = open(&input.join("original"))?;
    let initial = db.get(note)?;
    let save = |title: &str| Draft {
        title: title.to_owned(),
        body: initial.body.clone(),
    };
    let plain = db.save(note, initial.revision, save("  示例 \" & <符号> / 缩进  "))?;
    result["plain"] = export(&db, note, plain, &output.join("plain"))?;
    let rich = db.edit_title(
        note,
        plain,
        vec![
            part(Some(0), "原版 & <新>", "strong"),
            part(None, " / ", ""),
            part(None, "指南", "em"),
        ],
    )?;
    result["rich"] = export(&db, note, rich, &output.join("rich"))?;
    let back = db.restore(note, rich, initial.revision)?;
    result["restore_plain"] = export(&db, note, back, &output.join("restore_plain"))?;
    let long = db.save(note, back, save(&"甲".repeat(600)))?;
    result["long"] = export(&db, note, long, &output.join("long"))?;
    let empty = db.save(note, long, save(""))?;
    result["empty"] = export(&db, note, empty, &output.join("empty"))?;
    db.export_snapshot(book, &output.join("snapshot_original"))?;

    // Start from a fresh import of the kernel's rich source, including its escape spelling.
    let (mut db, book, note) = open(&input.join("native_rich"))?;
    let first = db.get(note)?;
    assert_eq!(first.title, "原版 & <新> / 指南");
    let edit = db.edit_title(
        note,
        first.revision,
        vec![part(Some(0), "笔记 \"修订\" & 📚", "mark")],
    )?;
    result["edit_rich"] = export(&db, note, edit, &output.join("edit_rich"))?;
    let back = db.restore(note, edit, first.revision)?;
    result["restore_rich"] = export(&db, note, back, &output.join("restore_rich"))?;
    db.export_snapshot(book, &output.join("snapshot_native_rich"))?;

    let (db, book, note) = open(&input.join("manual"))?;
    assert_eq!(db.get(note)?.body, "");
    result["manual"] = export(&db, note, db.get(note)?.revision, &output.join("manual"))?;
    db.export_snapshot(book, &output.join("snapshot_manual"))?;
    println!("{result}");
    Ok(())
}
