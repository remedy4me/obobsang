use obobsang::{Draft, Store, blocks::Edit};
use std::path::PathBuf;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = PathBuf::from(std::env::args_os().nth(1).expect("empty destination"));
    let guide = std::env::args_os().nth(2);
    let mut db = Store::open(":memory:")?;
    let book = if let Some(dir) = guide {
        db.import_workspace(&std::fs::canonicalize(dir)?)?.books[0]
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
    db.export_current(book, &root)?;
    println!(
        "{}",
        serde_json::json!({"parent":db.document(parent,2)?["ID"],"child":db.document(child,3)?["ID"],"target":target})
    );
    Ok(())
}
