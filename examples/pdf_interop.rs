// Harness for tests/pdf_compat.py. All paths are inside its disposable profile.
#[path = "../tests/support/pdf.rs"]
mod support;
use obobsang::{Store, pdf::Edit};
use serde_json::json;
use std::{fs, path::PathBuf};
fn main() {
    let mut args = std::env::args_os().skip(1);
    let action = args.next().unwrap();
    let root = PathBuf::from(args.next().unwrap());
    if action == "fixture" {
        fs::write(root, support::fixture()).unwrap();
        return;
    }
    assert_eq!(action, "edit");
    let mut store = Store::open(root.join("state.sqlite")).unwrap();
    let book = store.import_workspace(&root.join("source")).unwrap().books[0];
    let id = store.tree(book).unwrap()[0].id;
    let asset = store
        .assets(id)
        .unwrap()
        .into_iter()
        .find(|a| a.path.ends_with(".pdf"))
        .unwrap();
    let revision = store.get(id).unwrap().revision;
    let pdf = store.pdf_input(id, revision, asset.id).unwrap();
    let page = pdf.render(1, None).unwrap();
    assert_eq!(page.annotations.len(), 1);
    assert_eq!(page.annotations[0].content, "A < B");
    let page = pdf.render(2, None).unwrap();
    assert_eq!(page.image.rotation, 90);
    let word = &page.image.words[0];
    let pending = pdf
        .prepare(
            &page.version,
            Edit::Add {
                page: 2,
                rects: vec![word.rect],
                text: word.text.clone(),
                color: 2,
                area: false,
                note: Some("批注回读".into()),
            },
        )
        .unwrap();
    let saved = store.pdf_commit(pending).unwrap();
    let doc = store.document(id, saved.revision.unwrap()).unwrap();
    println!(
        "{}",
        json!({"annotation":saved.annotation,"block":doc["Children"][1]["ID"]})
    );
    store.export_snapshot(book, &root.join("snapshot")).unwrap();
    store
        .export_current(book, &root.join("verify/workspace/data"))
        .unwrap();
}
