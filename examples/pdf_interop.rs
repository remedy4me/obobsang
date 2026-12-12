// Harness for tests/pdf_compat.py. All paths are inside its disposable profile.
#[path = "../tests/support/pdf.rs"]
mod support;
use obobsang::{
    Store,
    pdf::{Edit, Selection},
};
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
    let revision = saved.revision.unwrap();
    let open = || store.pdf_input(id, revision, asset.id).unwrap();
    let first = open().render(1, None).unwrap();
    let cross = open()
        .prepare(
            &first.version,
            Edit::Mark {
                pages: vec![
                    Selection {
                        page: 1,
                        rects: vec![first.image.words[1].rect],
                    },
                    Selection {
                        page: 2,
                        rects: vec![word.rect],
                    },
                ],
                area: false,
                border: false,
                color: 1,
                text: "book Rotated".into(),
                note: None,
            },
        )
        .unwrap();
    let crossing = store.pdf_commit(cross).unwrap().annotation;
    let view = open().render(1, Some(&crossing)).unwrap();
    let update = open()
        .prepare(
            &view.version,
            Edit::Update {
                annotation: crossing.clone(),
                text: Some("book < Rotated & more".into()),
                color: Some(7),
                border: Some(true),
                region: None,
                note: Some("双页".into()),
            },
        )
        .unwrap();
    let updated = store.pdf_commit(update).unwrap();
    assert_eq!(updated.annotation, crossing);
    let revision = updated.revision.unwrap();
    let doc = store.document(id, revision).unwrap();
    let check = store.pdf_input(id, revision, asset.id).unwrap();
    let view = check.render(2, None).unwrap();
    let n = view.annotations.iter().find(|n| n.id == crossing).unwrap();
    assert_eq!(n.pages, [1, 2]);
    assert!(n.border && !n.area);
    let impact = store
        .pdf_impact(id, revision, asset.id, &view.version, &crossing)
        .unwrap();
    assert_eq!(impact.blocks, 1);
    let removed = check
        .prepare(
            &view.version,
            Edit::Remove {
                annotation: crossing.clone(),
            },
        )
        .unwrap();
    assert!(store.pdf_commit(removed).is_err());
    println!(
        "{}",
        json!({"annotation":saved.annotation,"block":doc["Children"][1]["ID"],
        "crossing":crossing,"cross_block":doc["Children"][2]["ID"]})
    );
    store.export_snapshot(book, &root.join("snapshot")).unwrap();
    store
        .export_current(book, &root.join("verify/workspace/data"))
        .unwrap();
}
