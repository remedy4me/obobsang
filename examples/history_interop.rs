// Drive only disposable fixtures constructed by tests/history_compat.py.
use obobsang::{Store, native_history::Query};
use std::path::PathBuf;
fn main() {
    let root = PathBuf::from(std::env::args_os().nth(1).unwrap());
    let input = root.join("source");
    let state = root.join("data.sqlite");
    let mut db = Store::open(&state).unwrap();
    let book = db.import_workspace(&input).unwrap().books[0];
    let note = db.tree(book).unwrap()[0].id;
    assert_eq!(db.get(note).unwrap().body, "current text");
    let batch = db
        .history_source(book)
        .unwrap()
        .read(&input, "", "")
        .unwrap();
    let report = db.import_native_history(batch).unwrap();
    assert_eq!(report.added, 2, "{report:?}");
    drop(db);
    let db = Store::open(state).unwrap();
    let mut paths = vec![];
    let mut missing = 0;
    for entry in db.native_history(book, Query::default()).unwrap().items {
        paths.push(format!("/history/{}", entry.path));
        let view = db.compare_native_history(book, entry.entry).unwrap();
        if let Some(current) = view.current {
            assert_eq!(view.note, Some(note));
            assert_eq!(current.body, "current text");
            assert_eq!(view.historical.body, "archived text");
        } else {
            assert_eq!(view.historical.body, "orphan text");
            missing += 1;
        }
        let id = db
            .restore_native_history(book, entry.entry, &view.token)
            .unwrap();
        assert_eq!(db.get(id).unwrap().body, view.historical.body);
    }
    assert_eq!(missing, 1);
    db.export_snapshot(book, &root.join("original")).unwrap();
    db.export_current(book, &root.join("verify/workspace/data"))
        .unwrap();
    paths.sort();
    println!("{}", serde_json::to_string(&paths).unwrap());
}
