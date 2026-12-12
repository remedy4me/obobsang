use obobsang::Store;
use std::{fs, path::Path};
fn compare(orig: &Path, copy: &Path) -> std::io::Result<usize> {
    let mut count = 0;
    for file in fs::read_dir(orig)? {
        let file = file?;
        if file.file_name() == ".gitignore" {
            continue;
        }
        let path = copy.join(file.file_name());
        if file.file_type()?.is_dir() {
            count += compare(&file.path(), &path)?
        } else {
            assert_eq!(
                fs::read(file.path())?,
                fs::read(&path)?,
                "{}",
                path.display()
            );
            count += 1;
        }
    }
    Ok(count)
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let guide = fs::canonicalize(std::env::args_os().nth(1).expect("guide directory"))?;
    let tmp = tempfile::tempdir()?;
    let output = tmp.path().join("data");
    let mut db = Store::open(tmp.path().join("import.sqlite"))?;
    let stats = db.import_workspace(&guide)?;
    println!("{stats:?}");
    assert_eq!(stats.notes, 434);
    let mut nested = 0;
    for book in &stats.books {
        nested += db
            .tree(*book)?
            .iter()
            .filter(|n| n.parent.is_some())
            .count();
    }
    assert!(nested > 0);
    db.export_snapshot(stats.books[0], &output)?;
    let count = compare(&guide, &output)?;
    assert_eq!(count, stats.notes + stats.files);
    println!("verified {count} files including {nested} nested documents");
    let current = tmp.path().join("current");
    db.export_current(stats.books[0], &current)?;
    let mut reopened = Store::open(tmp.path().join("reopened.sqlite"))?;
    let r = reopened.import_workspace(&current)?;
    assert_eq!(
        (r.notes, r.files, r.bytes),
        (stats.notes, stats.files, stats.bytes)
    );
    for book in stats.books {
        for n in db.tree(book)? {
            let note = db.get(n.id)?;
            let before = db.document(n.id, note.revision)?;
            let after = reopened.document(n.id, 1)?;
            assert!(before == after, "changed structure on document {}", n.id);
        }
    }
    println!(
        "verified {} current documents after export and reimport",
        r.notes
    );
    Ok(())
}
