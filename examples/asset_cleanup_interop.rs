// Used by tests/asset_cleanup_compat.py with a disposable workspace only.
use obobsang::{Store, assets::AssetSelection};
use std::path::PathBuf;
fn main() {
    let root = PathBuf::from(std::env::args_os().nth(1).unwrap());
    let state = root.join("state.sqlite");
    let mut db = Store::open(&state).unwrap();
    let book = db.import_workspace(&root.join("source")).unwrap().books[0];
    let report = db.asset_report(book).unwrap();
    assert_eq!(report.files.len(), 2);
    let item = report.files.iter().find(|f| f.token.is_some()).unwrap();
    assert_eq!(item.path, "assets/loose.txt");
    db.change_assets(
        book,
        false,
        &[AssetSelection {
            id: item.id,
            token: item.token.clone().unwrap(),
        }],
    )
    .unwrap();
    drop(db);
    let db = Store::open(&state).unwrap();
    db.export_current(book, &root.join("clean/workspace/data"))
        .unwrap();
    db.export_snapshot(book, &root.join("snapshot")).unwrap();
    let archived = db
        .asset_report(book)
        .unwrap()
        .files
        .into_iter()
        .find(|f| f.status == "archived")
        .unwrap();
    db.change_assets(
        book,
        true,
        &[AssetSelection {
            id: archived.id,
            token: archived.token.unwrap(),
        }],
    )
    .unwrap();
    db.export_current(book, &root.join("restored/workspace/data"))
        .unwrap();
    println!("{}", serde_json::to_string(&report).unwrap());
}
