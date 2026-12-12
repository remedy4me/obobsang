//! Replay the native moves and tag edits prepared by tests/tag_order_compat.py.
use obobsang::{Store, tags::TagChange};
use serde_json::{Value, json};
use std::{env, error::Error, fs, io, path::Path};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn state(db: &Store, book: i64) -> Result<Value> {
    let order = db.tag_order(Some(book))?;
    assert!(order.editable, "{}", order.reason);
    assert!(!order.token.is_empty());
    assert_eq!(db.tag_order(None)?.labels, order.labels);
    Ok(json!({
        "labels":order.labels,
        "manual":db.api("/api/tag/getTag", &json!({"sort":6})),
        "natural":db.api("/api/tag/getTag", &json!({"sort":4})),
    }))
}

fn first_move(data: &Path, output: &Path) -> Result<Value> {
    let mut db = Store::open(":memory:")?;
    let book = db.import_workspace(data)?.books[0];
    let initial = state(&db, book)?;
    assert_eq!(initial["natural"], initial["manual"]);
    db.export_current(book, &output.join("automatic"))?;
    let order = db.tag_order(Some(book))?;
    assert!(db.reorder_tag(Some(book), "Planner", "AT&T", "before", &order.token)?);
    db.export_current(book, &output.join("created"))?;
    Ok(json!({"automatic":initial, "created":state(&db, book)?}))
}

fn replay(blank: &Path, data: &Path, output: &Path, moves: Vec<[String; 3]>) -> Result<Value> {
    fs::create_dir(output)?;
    let mut snapshots = first_move(blank, output)?;
    let profile = output.join("profile.sqlite");
    let mut db = Store::open(&profile)?;
    let import = db.import_workspace(data)?;
    assert_eq!(import.books.len(), 1);
    let book = import.books[0];
    let start = db.tag_order(Some(book))?;
    assert!(start.editable, "{}", start.reason);

    // A move across parents, a hidden target, and an effective no-op must
    // leave both the saved slots and the current order token untouched.
    for (label, target) in [("Plan/Day2", "Planner"), ("Hidden", "AT&T")] {
        assert!(
            db.reorder_tag(Some(book), label, target, "before", &start.token)
                .is_err()
        );
    }
    assert!(!db.reorder_tag(Some(book), "Planner", "AT&T", "before", &start.token)?);
    assert_eq!(db.tag_order(Some(book))?.token, start.token);
    snapshots["initial"] = state(&db, book)?;
    db.export_current(book, &output.join("initial"))?;

    for (i, [label, target, position]) in moves.into_iter().enumerate() {
        let token = db.tag_order(Some(book))?.token;
        assert!(db.reorder_tag(Some(book), &label, &target, &position, &token)?);
        if i == 0 {
            assert!(
                db.reorder_tag(Some(book), &label, &target, "after", &token)
                    .is_err()
            );
        }
        let name = format!("move-{i}");
        snapshots[&name] = state(&db, book)?;
        db.export_current(book, &output.join(&name))?;
    }
    drop(db);
    let db = Store::open(&profile)?;
    snapshots["moved"] = state(&db, book)?;
    db.export_current(book, &output.join("moved"))?;

    let rename = TagChange::Rename {
        old: "Plan".into(),
        new: "Work".into(),
    };
    let remove = TagChange::Remove {
        labels: vec!["Plan".into()],
    };
    for (name, change, count) in [("rename", rename, 14), ("remove", remove, 4)] {
        let preview = db.preview_tags(Some(book), &change)?;
        assert_eq!((preview.notes.len(), preview.total), (2, count));
        let batch = db.apply_tags(Some(book), &change, &preview.token)?;
        snapshots[name] = state(&db, book)?;
        db.export_current(book, &output.join(name))?;
        assert_eq!(db.undo_tags(&batch.undo)?, 2);
        let restored = format!("undo-{name}");
        snapshots[&restored] = state(&db, book)?;
        db.export_current(book, &output.join(restored))?;
    }
    Ok(snapshots)
}

fn main() -> Result<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let [blank, data, output] = args.as_slice() else {
        return Err(
            "expected UNRANKED_DATA RANKED_DATA NEW_DIRECTORY and JSON moves on stdin".into(),
        );
    };
    let moves = serde_json::from_reader(io::stdin().lock())?;
    let snapshots = replay(Path::new(blank), Path::new(data), Path::new(output), moves)?;
    println!("{snapshots}");
    Ok(())
}
