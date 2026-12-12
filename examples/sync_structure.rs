//! Synthetic local profile for tests/sync_structure.py. This helper never
//! handles a secret or opens a network connection.
use obobsang::{Store, blocks::Edit};
use serde_json::json;
use std::{env, fs, path::Path};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mode = env::args().nth(1).ok_or("missing mode")?;
    let root = env::current_dir()?;
    let profile = root.join("profile");
    let database = profile.join("notes.sqlite");
    if mode == "init" {
        fs::create_dir(&profile)?;
        let mut db = Store::open(&database)?;
        let book = db.import_workspace(&root.join("original"))?.books[0];
        db.export_current(book, &root.join("baseline/data"))?;
        println!("{}", json!({"book":book}));
        return Ok(());
    }
    if !database.is_file() || !Path::new("original/data").is_dir() {
        return Err("missing isolated test fixture".into());
    }
    let peer = mode == "peer";
    let mut db = if peer {
        Store::open(":memory:")?
    } else {
        Store::open(&database)?
    };
    let book = if peer {
        db.import_workspace(&root.join("original"))?.books[0]
    } else {
        env::args().nth(2).ok_or("missing book")?.parse()?
    };
    let tree = db.tree(book)?;
    let find = |name: &str| tree.iter().find(|n| n.title == name).unwrap().id;
    let moving = find("传输 🌱");
    let target = find("目标目录");
    let edit = |id, value: &str| -> obobsang::Result<i64> {
        db.edit(
            id,
            db.get(id)?.revision,
            vec![Edit::Text {
                path: vec![0, 0],
                text: value.into(),
            }],
        )
    };
    match mode.as_str() {
        "edit" => {
            edit(moving, "mine locally changed")?;
            edit(find("待回收"), "keep even in trash")?;
            db.export_current(book, &root.join("before"))?;
        }
        "peer" => {
            edit(moving, "moved and edited by peer")?;
            db.move_note(moving, db.get(moving)?.revision, Some(target), book)?;
            for item in [find("回收子页"), find("待回收")] {
                db.trash(item, db.get(item)?.revision, true)?;
            }
            db.export_current(book, &root.join("peer"))?;
        }
        "after" | "restored" => {
            let note = db.get(moving)?;
            let asset = db
                .assets(moving)?
                .into_iter()
                .find(|a| a.path == "assets/private.dat")
                .unwrap();
            assert_eq!(db.asset_bytes(asset.id)?, fs::read("private.dat")?);
            if mode == "after" {
                assert_eq!(note.body, "moved and edited by peer");
                assert_eq!(
                    tree.iter().find(|n| n.id == moving).unwrap().parent,
                    Some(target)
                );
                assert_eq!(tree.len(), 3);
                db.export_snapshot(book, &root.join("original-copy"))?;
            } else {
                assert_eq!(note.body, "mine locally changed");
                assert_eq!(db.get(find("待回收"))?.body, "keep even in trash");
                assert_eq!(tree.iter().find(|n| n.id == moving).unwrap().parent, None);
                assert_eq!(tree.len(), 5);
            }
            db.export_current(book, &root.join(&mode))?;
        }
        _ => return Err("unknown mode".into()),
    }
    Ok(())
}
