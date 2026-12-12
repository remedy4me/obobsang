//! Exercise per-block database choices in the unmodified Chinese SiYuan guide.
//! tests/av_view_compat.py supplies a disposable destination and the guide notebook.
use obobsang::Store;
use serde_json::json;
use std::{error::Error, fs, path::PathBuf};

const DOCUMENT: &str = "20240208113259-nykkvaq";
const BLOCK: &str = "20240208155914-zazoj5v";
const AV: &str = "20240208155918-uylgwbj";
const TABLE: &str = "20240208155918-7wjzu7p";
const GALLERY: &str = "20250615173530-5yn6s87";
const OTHER_DOC: &str = "20261026000000-avdoc01";
const MIRROR: &str = "20261026000001-avmir01";
const FALLBACK: &str = "20261026000002-avmir02";

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args_os().skip(1);
    let destination = args
        .next()
        .ok_or("expected output data directory or --read-back")?;
    let guide = fs::canonicalize(args.next().ok_or("expected guide notebook or workspace")?)?;
    let mut db = Store::open(":memory:")?;
    let book = db.import_workspace(&guide)?.books[0];
    if destination == "--read-back" {
        // The Go API has just switched the two blocks in opposite directions.
        let from = db.tree(book)?[0].id;
        for (block, view) in [(BLOCK, GALLERY), (MIRROR, TABLE), (FALLBACK, TABLE)] {
            let note = db
                .resolve_block(from, block)?
                .ok_or("missing reimported block")?;
            let selected = db.database_view(note, db.get(note)?.revision, block)?;
            assert_eq!(selected.view, view);
            assert_eq!(selected.gallery, view == GALLERY);
        }
        println!("Rust reopened all three database blocks after the native view changes.");
        return Ok(());
    }
    let output = PathBuf::from(destination);
    let id = db
        .resolve_block(db.tree(book)?[0].id, BLOCK)?
        .ok_or("missing guide database block")?;
    let source = db.original(id)?;
    let revision = db.get(id)?.revision;
    let chosen = db.database_view(id, revision, BLOCK)?;
    assert_eq!(chosen.view, GALLERY);
    assert!(chosen.gallery && chosen.explicit);
    let file = chosen.file;
    let version = db.gallery_view(file, GALLERY)?.revision;

    // This AV has a legacy top-level viewID pointing to gallery. A block
    // without a preference must still open its first view, the table.
    let other = json!({
        "Type":"NodeDocument", "Spec":"2", "ID":OTHER_DOC,
        "Properties":{"id":OTHER_DOC,"updated":"20261026000000","title":"同库不同视图"},
        "Children":[
            {"Type":"NodeAttributeView","ID":MIRROR,"AttributeViewID":AV,"AttributeViewType":"table",
             "Properties":{"id":MIRROR,"updated":"20261026000001","custom-sy-av-view":TABLE,
                "custom-sy-av-visible-views":format!("{GALLERY}, {TABLE},{GALLERY}")}},
            {"Type":"NodeAttributeView","ID":FALLBACK,"AttributeViewID":AV,"AttributeViewType":"gallery",
             "Properties":{"id":FALLBACK,"updated":"20261026000002"}}
        ]
    }).to_string();
    let mirror = db.import(book, vec![other.clone()])?[0];
    for block in [MIRROR, FALLBACK] {
        let view = db.database_view(mirror, 1, block)?;
        assert_eq!(view.file, file);
        assert_eq!(view.view, TABLE);
        assert!(!view.gallery);
        assert_eq!(view.explicit, block == MIRROR);
        if block == MIRROR {
            assert_eq!(view.visible.unwrap(), [TABLE, GALLERY]);
        }
    }

    let revision = db.set_database_view(id, revision, BLOCK, file, version, TABLE)?;
    let mirror_revision = db.set_database_view(mirror, 1, MIRROR, file, version, GALLERY)?;
    let current = db.database_view(id, revision, BLOCK)?;
    assert_eq!(current.view, TABLE);
    assert!(!current.gallery && current.explicit);
    let mirrored = db.database_view(mirror, mirror_revision, MIRROR)?;
    assert_eq!(mirrored.view, GALLERY);
    assert!(mirrored.gallery && mirrored.explicit);
    assert_eq!(
        db.database_view(mirror, mirror_revision, FALLBACK)?.view,
        TABLE
    );
    assert_eq!(db.table_view(file, TABLE)?.revision, version);
    assert_eq!(db.original(id)?, source);
    assert_eq!(db.original(mirror)?, other);
    db.export_current(book, &output)?;
    let av = format!("storage/av/{AV}.json");
    assert_eq!(fs::read(guide.join(&av))?, fs::read(output.join(av))?);
    println!(
        "{}",
        json!({"doc":DOCUMENT,"block":BLOCK,"av":AV,"table":TABLE,"gallery":GALLERY,
        "other":OTHER_DOC,"mirror":MIRROR,"fallback":FALLBACK})
    );
    Ok(())
}
