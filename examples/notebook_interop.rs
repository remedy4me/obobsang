//! Run on the native workspace copies prepared by tests/notebook_compat.py.
use obobsang::{Draft, Store};
use serde_json::{Value, json};
use std::{collections::HashSet, path::PathBuf};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn book_id(db: &Store, name: &str) -> Result<i64> {
    Ok(db
        .books()?
        .iter()
        .find(|b| b.name == name)
        .ok_or("missing notebook")?
        .id)
}

fn note_id(db: &Store, book: i64, title: &str) -> Result<i64> {
    Ok(db
        .tree(book)?
        .iter()
        .find(|n| n.title == title)
        .ok_or("missing note")?
        .id)
}

fn doc_id(db: &Store, id: i64) -> Result<String> {
    let root = db.document(id, db.get(id)?.revision)?;
    Ok(root["ID"].as_str().ok_or("missing document ID")?.to_owned())
}

fn state(db: &Store, workspace: i64) -> Result<Value> {
    let mut tree = json!({});
    let mut names = HashSet::new();
    for book in db
        .books()?
        .into_iter()
        .filter(|b| b.workspace == Some(workspace))
    {
        names.insert(book.name.clone());
        let mut notes = json!({});
        for entry in db.tree(book.id)? {
            let parent = entry.parent.map(|id| doc_id(db, id)).transpose()?;
            notes[doc_id(db, entry.id)?] = json!({"title":entry.title, "parent":parent});
        }
        tree[&book.name] = notes;
    }
    let listing = db.api("/api/notebook/lsNotebooks", &json!({}));
    assert_eq!(listing["code"], 0);
    let mut notebooks = Vec::new();
    let mut summaries = Vec::new();
    for book in listing["data"]["notebooks"]
        .as_array()
        .ok_or("missing listing")?
    {
        if names.contains(book["name"].as_str().ok_or("missing book name")?) {
            let info = db.api(
                "/api/notebook/getNotebookInfo",
                &json!({"notebook":book["id"]}),
            );
            assert_eq!(info["code"], 0);
            let saved = &info["data"]["boxInfo"];
            summaries.push(
                json!({"id":saved["id"], "name":saved["name"], "docCount":saved["docCount"]}),
            );
            notebooks.push(book);
        }
    }
    assert_eq!(notebooks.len(), names.len());
    Ok(json!({"tree":tree,"notebooks":notebooks,"summaries":summaries}))
}

fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let input = PathBuf::from(args.next().ok_or("missing workspace")?);
    let output = PathBuf::from(args.next().ok_or("missing output directory")?);
    let mode = args.next();
    let mut db = Store::open(":memory:")?;
    let report = db.import_workspace(&input)?;
    let workspace = report.workspace;
    let before = state(&db, workspace)?;
    if mode.as_deref().is_some_and(|arg| arg == "--box-doc") {
        let old = "思源笔记用户指南";
        let new = "指南 & 笔记 📚";
        let book = book_id(&db, old)?;
        let note = note_id(&db, book, old)?;
        let original = db.get(note)?;
        let source = db.document(note, original.revision)?;
        db.rename_book(book, old, new)?;
        let current = db.get(note)?;
        assert_eq!(current.title, new);
        assert_eq!(current.revision, original.revision + 1);
        assert_eq!(note_id(&db, book, new)?, note);
        let updated = db.document(note, current.revision)?;
        assert_eq!(source["ID"], updated["ID"]);
        assert_eq!(source["Children"], updated["Children"]);
        let after = state(&db, workspace)?;
        db.export_snapshot(book, &output.join("snapshot"))?;
        db.export_current(book, &output.join("current"))?;
        println!(
            "{}",
            json!({"before":before,"after":after,"root":updated["ID"]})
        );
        return Ok(());
    }
    if mode.as_deref().is_some_and(|arg| arg == "--read-back") {
        db.export_snapshot(report.books[0], &output.join("snapshot"))?;
        println!("{before}");
        return Ok(());
    }
    assert_eq!(report.notes, 3);
    let origin = book_id(&db, "原版书架 📚")?;
    let seed = book_id(&db, "校验本")?;
    let parent = note_id(&db, origin, "待读资料")?;
    let child = note_id(&db, origin, "阅读摘录")?;
    db.rename_book(origin, "原版书架 📚", "书架 · 已改名")?;
    assert!(db.rename_book(origin, "原版书架 📚", "过期请求").is_err());
    db.rename_book(seed, "校验本", "存档 & 检查")?;
    let destination = db.add_workspace_book(workspace, "中文工作本 🌿")?;
    let empty = db.add_workspace_book(workspace, "待命名空本")?;
    db.rename_book(empty, "待命名空本", "中文空本")?;
    assert!(db.tree(empty)?.is_empty());
    let root = db.create(
        destination,
        Draft {
            title: "整理目录".into(),
            body: "从新本创建的正文".into(),
        },
    )?;
    db.move_note(parent, db.get(parent)?.revision, Some(root), destination)?;
    assert_eq!(db.get(child)?.book, destination);
    let after = state(&db, workspace)?;
    db.export_snapshot(destination, &output.join("snapshot"))?;
    db.export_current(empty, &output.join("current"))?;

    // Standalone books have no imported conf.json. Export separately and
    // verify the new name when SiYuan opens that independent workspace.
    let local = db.add_book("本地草稿")?;
    db.rename_book(local, "本地草稿", "本地独立本")?;
    db.export_current(local, &output.join("standalone"))?;
    println!(
        "{}",
        json!({"before":before,"after":after,"root":doc_id(&db,root)?})
    );
    Ok(())
}
