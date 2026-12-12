use obobsang::{Draft, Store, assets::AssetChange, book_state::Change};
use serde_json::{Value, json};
use std::{fs, path::Path};
use tempfile::tempdir;
fn put(root: &Path, path: &str, bytes: impl AsRef<[u8]>) {
    let file = root.join(path);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, bytes).unwrap();
}
fn mark(path: &str) -> Value {
    json!({"Type":"NodeTextMark","TextMarkType":"a strong","TextMarkAHref":path,"TextMarkTextContent":path,"custom":"unchanged"})
}
fn seed(root: &Path, links: Vec<Value>) {
    for (i, children) in links.into_iter().enumerate() {
        let folder = if i == 0 { "a" } else { "b" };
        put(
            root,
            &format!("{folder}/.siyuan/conf.json"),
            json!({"name":folder}).to_string(),
        );
        put(root,&format!("{folder}/doc{i}.sy"),json!({"ID":format!("doc{i}"),"Spec":"2","Type":"NodeDocument","Properties":{"title":format!("note{i}")},"Children":children}).to_string());
    }
}
fn rename(id: i64) -> AssetChange {
    AssetChange::Rename {
        id,
        name: "归档".into(),
    }
}
fn lookup(db: &Store, book: i64, path: &str) -> i64 {
    db.asset_report(book)
        .unwrap()
        .files
        .into_iter()
        .find(|f| f.path == path)
        .unwrap()
        .id
}
fn plan(db: &Store, book: i64, c: &AssetChange) -> String {
    let p = db.preview_asset_change(book, c).unwrap();
    db.apply_asset_change(book, c, &p.key, &p.token).unwrap();
    p.new
}
#[test]
fn multiple_books_encoding_media_images_history_trash_and_snapshot() {
    let tmp = tempdir().unwrap();
    let root = tmp.path().join("data");
    let path = "assets/一 页.wav";
    seed(
        &root,
        vec![
            json!([{"Type":"NodeParagraph","ID":"p","Children":[mark("assets/%E4%B8%80%20%E9%A1%B5.wav?x=1#t=1.2"),{"Type":"NodeImage","Children":[{"Type":"NodeLinkDest","Data":path}]}]}]),
            json!([{"Type":"NodeAudio","ID":"audio","Data":"<audio controls data-src='assets/一 页.wav#t=4' src=\"assets/一 页.wav\"></audio>"}]),
            json!([{"Type":"NodeParagraph","Children":[mark(path)]}]),
        ],
    );
    put(&root, path, b"abc");
    let mut db = Store::open(":memory:").unwrap();
    let books = db.import_workspace(&root).unwrap().books;
    let book = books[0];
    let trash = db
        .tree(books[1])
        .unwrap()
        .into_iter()
        .find(|n| n.title == "note2")
        .unwrap()
        .id;
    db.trash(trash, 1, true).unwrap();
    let action = rename(lookup(&db, book, path));
    let p = db.preview_asset_change(book, &action).unwrap();
    assert_eq!(p.impacts.len(), 2);
    assert_eq!(p.impacts.iter().map(|f| f.links).sum::<usize>(), 4);
    assert!(p.new.starts_with("assets/归档-") && p.new.ends_with(".wav"));
    assert!(
        db.apply_asset_change(book, &action, &p.key, "stale")
            .is_err()
    );
    assert_eq!(db.asset_report(book).unwrap().files.len(), 1);
    assert!(db.history(p.impacts[0].id).unwrap().is_empty());
    db.apply_asset_change(book, &action, &p.key, &p.token)
        .unwrap();
    assert!(
        db.apply_asset_change(book, &action, &p.key, &p.token)
            .is_err()
    );
    assert_eq!(db.get(trash).unwrap().revision, 2);
    for f in &p.impacts {
        assert_eq!(db.get(f.id).unwrap().revision, 2);
        assert_eq!(db.history(f.id).unwrap().len(), 1);
    }
    let current = tmp.path().join("current");
    db.export_current(book, &current).unwrap();
    assert!(!current.join(path).exists());
    assert_eq!(fs::read(current.join(&p.new)).unwrap(), b"abc");
    let first = fs::read_to_string(current.join("a/doc0.sy")).unwrap();
    assert!(first.contains("assets/%E5%BD%92%E6%A1%A3-") && first.contains("?x=1#t=1.2"));
    assert!(first.contains("unchanged") && first.contains(&p.new));
    let second = fs::read_to_string(current.join("b/doc1.sy")).unwrap();
    assert!(second.contains(&format!("data-src='{}#t=4'", p.new)));
    let original = tmp.path().join("original");
    db.export_snapshot(book, &original).unwrap();
    assert!(!original.join(&p.new).exists());
    for file in ["a/doc0.sy", "b/doc1.sy", "b/doc2.sy", path] {
        assert_eq!(
            fs::read(original.join(file)).unwrap(),
            fs::read(root.join(file)).unwrap()
        )
    }
    assert!(
        !db.preview_local_sync(book, &root)
            .unwrap()
            .changes
            .iter()
            .any(|item| item.kind == "resource")
    );
    db.restore(p.impacts[0].id, 2, 1).unwrap();
    let restored = tmp.path().join("restored");
    db.export_current(book, &restored).unwrap();
    assert!(restored.join(path).is_file());
    assert!(restored.join(&p.new).is_file());
}
#[test]
fn duplicates_are_byte_checked_and_isolated_by_scope() {
    let tmp = tempdir().unwrap();
    let root = tmp.path().join("data");
    let old = "assets/old.txt";
    let dest = "assets/keep.txt";
    seed(
        &root,
        vec![json!([{"Type":"NodeParagraph","Children":[mark(old),mark(dest)]}])],
    );
    for path in [old, dest, "assets/wrong.pdf", "a/assets/private.txt"] {
        put(&root, path, b"abc")
    }
    put(&root, "assets/other.txt", b"xyz");
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(&root).unwrap().books[0];
    assert_eq!(db.duplicate_assets(book).unwrap()[0].len(), 4);
    let reuse = |s| AssetChange::Reuse {
        id: lookup(&db, book, old),
        target: lookup(&db, book, s),
    };
    for wrong in [
        old,
        "assets/wrong.pdf",
        "assets/other.txt",
        "a/assets/private.txt",
    ] {
        assert!(
            db.preview_asset_change(book, &reuse(wrong)).is_err(),
            "{wrong}"
        );
    }
    let new = plan(&db, book, &reuse(dest));
    assert_eq!(&new, dest);
    let current = tmp.path().join("current");
    db.export_current(book, &current).unwrap();
    assert!(!current.join(old).exists() && current.join(dest).exists());
    assert!(
        !fs::read_to_string(current.join("a/doc0.sy"))
            .unwrap()
            .contains(old)
    );
    assert!(
        db.asset_report(book)
            .unwrap()
            .files
            .iter()
            .any(|f| f.path == old && f.status == "retained" && f.token.is_none())
    );
}
#[test]
fn unsafe_or_unhandled_reference_vetoes_the_whole_operation() {
    for other in [
        json!([{"Type":"NodeWidget","Properties":{"data":"assets/x.pdf"}}]),
        json!([{"Type":"NodeParagraph","Children":[mark("https://example.invalid/assets/x.pdf")]}]),
        json!([{"Type":"NodeParagraph","Children":[mark("assets/x.pdf?box=other")]}]),
        json!([{"Type":"NodeParagraph","Children":[{"Type":"NodeText","Data":"assets/x.pdf"}]}]),
        json!([{"Type":"NodeParagraph","Children":[{"Type":"NodeText","Data":"assets%2Fx.pdf"}]}]),
    ] {
        let tmp = tempdir().unwrap();
        let path = "assets/x.pdf";
        seed(
            tmp.path(),
            vec![
                json!([{"Type":"NodeParagraph","Children":[mark(path)]}]),
                other,
            ],
        );
        put(tmp.path(), path, b"pdf");
        let mut db = Store::open(":memory:").unwrap();
        let books = db.import_workspace(tmp.path()).unwrap().books;
        let action = rename(lookup(&db, books[0], path));
        assert!(db.preview_asset_change(books[0], &action).is_err());
        assert_eq!(
            db.get(db.tree(books[0]).unwrap()[0].id).unwrap().revision,
            1
        );
    }
}
#[test]
fn shadowed_companion_template_ocr_and_closed_books() {
    for (extra, body) in [
        ("a/assets/x.pdf", "x"),
        ("assets/X.pdf", "x"),
        ("assets/x.pdf.sya", "{}"),
        ("templates/a.md", "[a](assets/x.pdf)"),
        ("assets/ocr-texts.json", r#"{"assets/x.pdf":"note"}"#),
        (
            "storage/av/test.json",
            r#"{"mAsset":[{"content":"assets/x.pdf"}]}"#,
        ),
    ] {
        let tmp = tempdir().unwrap();
        let path = "assets/x.pdf";
        seed(
            tmp.path(),
            vec![json!([{"Type":"NodeParagraph","Children":[mark(path)]}])],
        );
        put(tmp.path(), path, b"pdf");
        put(tmp.path(), extra, body);
        let mut db = Store::open(":memory:").unwrap();
        let book = db.import_workspace(tmp.path()).unwrap().books[0];
        let action = rename(lookup(&db, book, path));
        assert!(db.preview_asset_change(book, &action).is_err(), "{extra}");
    }
    let tmp = tempdir().unwrap();
    seed(
        tmp.path(),
        vec![
            json!([{"Type":"NodeParagraph","Children":[mark("assets/x.txt?box=a#f")]}]),
            json!([]),
        ],
    );
    put(tmp.path(), "a/assets/x.txt", b"abc");
    let mut db = Store::open(":memory:").unwrap();
    let books = db.import_workspace(tmp.path()).unwrap().books;
    let action = rename(lookup(&db, books[0], "a/assets/x.txt"));
    let p = db.preview_asset_change(books[0], &action).unwrap();
    for change in [Change::Close, Change::Open] {
        db.change_book(books[1], &db.book_catalog().unwrap().stamp, change)
            .unwrap();
        assert!(
            db.apply_asset_change(books[0], &action, &p.key, &p.token)
                .is_err()
        );
    }
    assert!(plan(&db, books[0], &action).starts_with("a/assets/归档-"));
}
#[test]
fn local_attachment_reuse_rename_and_no_traversal() {
    let db = Store::open(":memory:").unwrap();
    let id = db
        .create(
            1,
            Draft {
                title: "test".into(),
                body: "".into(),
            },
        )
        .unwrap();
    db.attach(id, 1, "a.txt", b"x").unwrap();
    db.attach(id, 2, "b.txt", b"x").unwrap();
    let rows = &db.duplicate_assets(1).unwrap()[0];
    let source = rows[0].id;
    for name in [
        "",
        "../bad",
        "/absolute",
        "c:evil",
        "%2f",
        "a?b",
        "abc#def",
        "x\\y",
        ".bad",
        "a\u{202e}b",
    ] {
        assert!(
            db.preview_asset_change(
                1,
                &AssetChange::Rename {
                    id: source,
                    name: name.into()
                }
            )
            .is_err()
        )
    }
    plan(
        &db,
        1,
        &AssetChange::Reuse {
            id: source,
            target: rows[1].id,
        },
    );
    let new = plan(&db, 1, &rename(rows[1].id));
    let out = tempdir().unwrap();
    let current = out.path().join("current");
    db.export_current(1, &current).unwrap();
    let folder = fs::read_dir(&current)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    assert!(folder.join(new).is_file());
    assert!(!folder.join(&rows[0].path).exists() && !folder.join(&rows[1].path).exists());
    db.restore(id, 5, 3).unwrap();
    assert_eq!(db.duplicate_assets(1).unwrap()[0].len(), 3);
}

#[test]
fn stale_after_other_writer_and_restored_file_persists_across_connections() {
    let tmp = tempdir().unwrap();
    let root = tmp.path().join("data");
    let path = "assets/photo.png";
    seed(
        &root,
        vec![
            json!([{"Type":"NodeParagraph","ID":"p","Children":[{"Type":"NodeImage","Children":[{"Type":"NodeLinkDest","Data":path}]}]}]),
        ],
    );
    put(&root, path, b"image");
    let state = tmp.path().join("profile.sqlite");
    let mut db = Store::open(&state).unwrap();
    let book = db.import_workspace(&root).unwrap().books[0];
    let action = rename(lookup(&db, book, path));
    let before = db.preview_asset_change(book, &action).unwrap();
    let writer = Store::open(&state).unwrap();
    let other = writer
        .create(
            book,
            Draft {
                title: "other".into(),
                body: "".into(),
            },
        )
        .unwrap();
    // The read-only exporter needs a stable ID for the other writer’s new note.
    writer.document(other, 1).unwrap();
    assert!(
        db.apply_asset_change(book, &action, &before.key, &before.token)
            .is_err()
    );
    assert_eq!(writer.get(before.impacts[0].id).unwrap().revision, 1);
    assert!(writer.history(before.impacts[0].id).unwrap().is_empty());
    assert_eq!(writer.asset_usage(book).unwrap().len(), 1);
    let new = plan(&db, book, &action);
    drop(db);
    drop(writer);
    let db = Store::read_only(&state).unwrap();
    assert!(
        db.asset_usage(book)
            .unwrap()
            .iter()
            .any(|a| a.path == path && a.status == "retained")
    );
    let dest = tmp.path().join("current");
    db.export_current(book, &dest).unwrap();
    assert!(dest.join(&new).is_file() && !dest.join(path).exists());
    let original = tmp.path().join("original");
    db.export_snapshot(book, &original).unwrap();
    assert!(original.join(path).is_file() && !original.join(&new).exists());
}

#[test]
fn renamed_local_media_exports_when_only_encoded_timestamp_remains() {
    let db = Store::open(":memory:").unwrap();
    let id = db
        .create(
            1,
            Draft {
                title: "note".into(),
                body: "".into(),
            },
        )
        .unwrap();
    let bytes = b"RIFF1234WAVE5678";
    db.attach(id, 1, "sample.wav", bytes).unwrap();
    let new = plan(&db, 1, &rename(db.assets(id).unwrap()[0].id));
    let media = db.media_info(id, 3, &[1]).unwrap();
    db.media_mark(id, 3, &[1], &media.token, 100, "").unwrap();
    db.edit(id, 4, vec![obobsang::blocks::Edit::Delete { index: 1 }])
        .unwrap();
    let root = tempdir().unwrap();
    let dest = root.path().join("export");
    db.export_current(1, &dest).unwrap();
    let folder = fs::read_dir(&dest).unwrap().next().unwrap().unwrap().path();
    assert_eq!(fs::read(folder.join(&new)).unwrap(), bytes);
}
