use obobsang::{
    Draft, Store,
    assets::{AssetSelection, AssetUsage},
    book_state::Change,
};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::{fs, path::Path};
use tempfile::tempdir;

fn put(root: &Path, path: &str, data: &[u8]) {
    let file = root.join(path);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, data).unwrap();
}
fn seed(root: &Path, nodes: Value) {
    for name in ["a", "b"] {
        put(
            root,
            &format!("{name}/.siyuan/conf.json"),
            json!({"name":name}).to_string().as_bytes(),
        );
        let children = if name == "a" {
            nodes.clone()
        } else {
            json!([])
        };
        put(root,&format!("{name}/{name}.sy"),json!({"ID":name,"Type":"NodeDocument","Spec":"2","Properties":{"title":name},"Children":children}).to_string().as_bytes());
    }
}
fn get(db: &Store, book: i64, filename: &str) -> AssetUsage {
    db.asset_report(book)
        .unwrap()
        .files
        .into_iter()
        .find(|v| v.path == format!("assets/{filename}"))
        .unwrap()
}
fn pick(db: &Store, book: i64, filename: &str) -> AssetSelection {
    let row = get(db, book, filename);
    AssetSelection {
        id: row.id,
        token: row.token.unwrap(),
    }
}
fn change(db: &Store, book: i64, change: Change) {
    db.change_book(book, &db.book_catalog().unwrap().stamp, change)
        .unwrap();
}
#[test]
fn missing_paths_are_current_and_scoped_to_each_block_even_without_assets() {
    let dir = tempdir().unwrap();
    let data = dir.path().join("data");
    seed(
        &data,
        json!([
            {"Type":"NodeParagraph","ID":"p1","Children":[
                {"Type":"NodeLinkDest","Data":"./assets/a%20b.png?p=1#x"},
                {"Type":"NodeLinkDest","Data":"/assets/a b.png"},
                {"Type":"NodeLinkDest","Data":"assets/folder/"},
                {"Type":"NodeLinkDest","Data":"assets/pkg.rtfd"},
                {"Type":"NodeLinkDest","Data":"//cdn.invalid/assets/not-local.jpg"},
                {"Type":"NodeLinkDest","Data":"https://example.invalid/assets/not-local.jpg"},
                {"Type":"NodeLinkDest","Data":"assets/b.pdf/20261027110000-ann0001"},
                {"Type":"NodeText","Data":"literal assets/no-link.png"}
            ]},
            {"Type":"NodeParagraph","ID":"p2","Children":[{"Type":"NodeTextMark","TextMarkType":"a","TextMarkAHref":"assets/a%20b.png"}]},
            {"Type":"NodeAudio","ID":"p3","Data":"<audio src=\"assets/x.mp3\"></audio>"},
            {"Type":"NodeAttributeView","ID":"p4","AttributeViewID":"av"}
        ]),
    );
    put(&data,"storage/av/av.json",json!({"id":"av","keyValues":[
        {"key":{"type":"block"},"values":[{"block":{},"blockID":"active"}]},
        {"key":{"type":"mAsset"},"values":[{"blockID":"active","mAsset":[{"content":"assets/active.jpg"}]},{"blockID":"deleted","mAsset":[{"content":"assets/deleted.jpg"}]}]}
    ]}).to_string().as_bytes());
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(&data).unwrap().books[0];
    let id = db.tree(book).unwrap()[0].id;
    let result = db.asset_report(book).unwrap();
    assert!(result.files.is_empty());
    let list = result
        .missing
        .iter()
        .map(|m| (m.path.as_str(), m.block.as_deref().unwrap()))
        .collect::<Vec<_>>();
    assert_eq!(
        list,
        vec![
            ("assets/a b.png", "p1"),
            ("assets/a b.png", "p2"),
            ("assets/active.jpg", "p4"),
            ("assets/x.mp3", "p3")
        ]
    );
    db.trash(id, 1, true).unwrap();
    assert!(db.asset_report(book).unwrap().missing.is_empty());
}

#[test]
fn reversible_overlay_offline_export_restart_legacy_reader_and_new_reference() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let data = root.join("data");
    seed(&data, json!([]));
    put(&data, "assets/free.png", b"original");
    let state = root.join("db");
    let mut db = Store::open(&state).unwrap();
    let book = db.import_workspace(&data).unwrap().books[0];
    let id = db.tree(book).unwrap()[0].id;
    let selection = pick(&db, book, "free.png");
    let key = selection.id;
    drop(db);
    Connection::open(&state)
        .unwrap()
        .execute_batch("DROP TABLE asset_quarantine")
        .unwrap();
    let reader = Store::read_only(&state).unwrap();
    assert_eq!(reader.asset_bytes(key).unwrap(), b"original");
    assert!(
        reader
            .change_assets(book, false, std::slice::from_ref(&selection))
            .is_err()
    );
    drop(reader);
    assert!(
        !Connection::open(&state)
            .unwrap()
            .table_exists(None, "asset_quarantine")
            .unwrap()
    );
    let db = Store::open(&state).unwrap();
    db.change_assets(book, false, std::slice::from_ref(&selection))
        .unwrap();
    drop(db);
    let reader = Store::read_only(&state).unwrap();
    assert_eq!(get(&reader, book, "free.png").status, "archived");
    assert!(reader.asset_bytes(key).is_err());
    assert!(reader.resources(book).unwrap().iter().all(|r| r.id != key));
    assert!(reader.assets(id).unwrap().is_empty());
    reader.export_current(book, &root.join("out")).unwrap();
    assert!(!root.join("out/assets/free.png").exists());
    reader
        .export_snapshot(book, &root.join("snapshot"))
        .unwrap();
    assert_eq!(
        fs::read(root.join("snapshot/assets/free.png")).unwrap(),
        b"original"
    );
    let db = Store::open(&state).unwrap();
    let restore = pick(&db, book, "free.png");
    db.change_assets(book, true, std::slice::from_ref(&restore))
        .unwrap();
    assert!(db.change_assets(book, false, &[selection]).is_err());
    db.change_assets(book, false, &[pick(&db, book, "free.png")])
        .unwrap();
    assert!(db.change_assets(book, true, &[restore]).is_err());
    db.create(
        book,
        Draft {
            title: "new".into(),
            body: "![image](assets/free.png)".into(),
        },
    )
    .unwrap();
    assert_eq!(db.asset_report(book).unwrap().missing.len(), 1);
    db.change_assets(book, true, &[pick(&db, book, "free.png")])
        .unwrap();
    assert!(db.asset_report(book).unwrap().missing.is_empty());
    assert_eq!(reader.asset_bytes(key).unwrap(), b"original");
    assert_eq!(get(&reader, book, "free.png").status, "referenced");
    assert_eq!(fs::read(data.join("assets/free.png")).unwrap(), b"original");
}
#[test]
fn stale_batch_rolls_back_and_cannot_cross_closed_or_partial_books() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let state = root.join("db");
    let data = root.join("data");
    seed(&data, json!([]));
    for p in ["assets/one.png", "assets/two.png", "a/assets/local.png"] {
        put(&data, p, b"data");
    }
    let mut db = Store::open(&state).unwrap();
    let books = db.import_workspace(&data).unwrap().books;
    let (book, other) = (books[0], books[1]);
    let items = || [pick(&db, book, "one.png"), pick(&db, book, "two.png")];
    let stale = items();
    assert!(db.change_assets(other, false, &stale).is_err());
    assert!(
        db.change_assets(
            book,
            false,
            &[pick(&db, book, "one.png"), pick(&db, book, "one.png")]
        )
        .is_err()
    );
    change(&db, other, Change::Close);
    assert!(db.asset_report(book).is_err());
    assert!(db.change_assets(book, false, &stale).is_err());
    change(&db, other, Change::Open);
    assert!(db.change_assets(book, false, &stale).is_err());
    let selected = items();
    let writer = Store::open(&state).unwrap();
    let id = writer
        .create(
            other,
            Draft {
                title: "late".into(),
                body: "[late](assets/two.png)".into(),
            },
        )
        .unwrap();
    assert!(db.change_assets(book, false, &selected).is_err());
    assert_eq!(get(&db, book, "one.png").status, "unused");
    writer
        .save(
            id,
            1,
            Draft {
                title: "later".into(),
                body: "none".into(),
            },
        )
        .unwrap();
    assert!(db.change_assets(book, false, &selected).is_err());
    assert_eq!(get(&db, book, "two.png").reason, "历史版本");
    let mut single = Store::open(":memory:").unwrap();
    let key = single.import_workspace(&data.join("a")).unwrap().books[0];
    assert!(
        single
            .asset_usage(key)
            .unwrap()
            .iter()
            .all(|x| x.token.is_none())
    );
}
#[test]
fn preserve_companions_templates_ambiguous_names_current_and_native_history() {
    let tmp = tempdir().unwrap();
    let state = tmp.path().join("db");
    let data = tmp.path().join("data");
    seed(&data, json!([]));
    for file in [
        "foo.pdf",
        "foo.pdf.sya",
        "cover.JPG",
        "cover.jpg",
        "photo.png",
        "x.mp3",
        "shared.png",
        "old.png",
        "held.png",
        "one/inside.txt",
        "free.txt",
        "slide.pdf",
    ] {
        put(&data, &format!("assets/{file}"), b"raw");
    }
    put(&data, "a/assets/shared.png", b"duplicate");
    put(&data, "templates/one.md", b"[x](assets/x.mp3)");
    put(
        &data,
        "assets/ocr-texts.json",
        br#"{"assets/photo.png":"sample"}"#,
    );
    put(
        &data,
        "storage/av/test.json",
        br#"{"keyValues":[{"values":[{"mAsset":[{"content":"assets/held.png"}]}]}]}"#,
    );
    let mut db = Store::open(&state).unwrap();
    let book = db.import_workspace(&data).unwrap().books[0];
    let side = Connection::open(&state).unwrap();
    side.execute(
        "INSERT INTO pdf_annotations(asset,payload) VALUES(?,X'7B7D')",
        [get(&db, book, "slide.pdf").id],
    )
    .unwrap();
    // The native-history module is optional on older v6 profiles.
    if !side.table_exists(None, "native_history").unwrap() {
        side.execute_batch("CREATE TABLE native_history(book INTEGER,raw TEXT,path TEXT,created TEXT,op TEXT,doc TEXT,digest BLOB,title TEXT,body TEXT)")
            .unwrap();
    }
    let raw =
        json!({"Type":"NodeDocument","Children":[{"Type":"NodeLinkDest","Data":"assets/old.png"}]})
            .to_string();
    side.execute(
        "INSERT INTO native_history(book,raw,path,created,op,doc,digest,title,body) VALUES(?,?,'a.sy','2026-01-01 00:00:00','update','a',zeroblob(32),'','')",
        (book, raw),
    )
    .unwrap();
    let report = db.asset_report(book).unwrap();
    let allowed = report
        .files
        .iter()
        .filter(|f| f.token.is_some())
        .map(|f| f.path.as_str())
        .collect::<Vec<_>>();
    assert_eq!(allowed, vec!["assets/free.txt"]);
}

#[test]
fn an_unresolved_database_or_invalid_sidecar_blocks_new_cleanup() {
    for unresolved in [true, false] {
        let tmp = tempdir().unwrap();
        let data = tmp.path().join("data");
        if unresolved {
            seed(
                &data,
                json!([{"Type":"NodeAttributeView","ID":"view","AttributeViewID":"absent"}]),
            );
        } else {
            seed(&data, json!([]));
            put(&data, "assets/ocr-texts.json", b"not json");
        }
        put(&data, "assets/maybe.png", b"raw");
        let mut db = Store::open(":memory:").unwrap();
        let book = db.import_workspace(&data).unwrap().books[0];
        let file = get(&db, book, "maybe.png");
        assert!(file.token.is_none());
        assert!(
            db.change_assets(
                book,
                false,
                &[AssetSelection {
                    id: file.id,
                    token: String::new()
                }]
            )
            .is_err()
        );
    }
}
