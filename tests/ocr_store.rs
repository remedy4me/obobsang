use obobsang::{Draft, Error, Store, blocks::Edit};
use serde_json::{Value, json};
use std::fs;
use tempfile::tempdir;

const DATA: &[u8] = include_bytes!("fixtures/ocr-eng.png");
fn note(db: &Store) -> i64 {
    db.create(
        1,
        Draft {
            title: "附件".into(),
            body: "正文".into(),
        },
    )
    .unwrap()
}

#[test]
fn corrections_are_versioned_separately_and_roundtrip_with_native_attachments() {
    let tmp = tempdir().unwrap();
    let path = tmp.path().join("notes.sqlite");
    let db = Store::open(&path).unwrap();
    let id = note(&db);
    db.attach(id, 1, "scan.png", DATA).unwrap();
    let image = &db.assets(id).unwrap()[0];
    let asset = image.id;
    let original = db.document(id, 2).unwrap();
    let first = db.ocr_get(id, asset).unwrap();
    assert!(first.portable);
    assert!(first.text.is_empty());
    assert_eq!(db.ocr_image(id, asset).unwrap(), DATA);
    assert!(db.ocr_get(note(&db), asset).is_err());
    assert!(
        db.ocr_save(id, asset, &first.version, &"a".repeat(256 * 1024 + 1))
            .is_err()
    );
    let peer = Store::open(&path).unwrap();
    let text = "本地校对 A&B\nInvoice 90731";
    peer.ocr_save(id, asset, &first.version, text).unwrap();
    assert!(matches!(
        db.ocr_save(id, asset, &first.version, "stale"),
        Err(Error::Conflict)
    ));
    assert_eq!(db.document(id, 2).unwrap(), original);
    let readonly = Store::read_only(&path).unwrap();
    for query in ["本", "地校", "本地校对", "invoice", "90731"] {
        assert_eq!(readonly.list(Some(1), false, query, 0).unwrap()[0].id, id);
    }
    assert_eq!(readonly.ocr_get(id, asset).unwrap().text, text);
    let backup = tmp.path().join("copy.sqlite");
    db.backup(&backup).unwrap();
    assert_eq!(
        Store::open(backup)
            .unwrap()
            .ocr_get(id, asset)
            .unwrap()
            .text,
        text
    );
    let out = tmp.path().join("export");
    db.export_current(1, &out).unwrap();
    let cache: Value =
        serde_json::from_slice(&fs::read(out.join("assets/ocr-texts.json")).unwrap()).unwrap();
    assert_eq!(
        cache[&first
            .path
            .split_once('/')
            .map(|(book, p)| format!("{p}?box={book}"))
            .unwrap()],
        text
    );
    let mut reopened = Store::open(":memory:").unwrap();
    let book = reopened.import_workspace(&out).unwrap().books[0];
    let new_id = reopened.list(Some(book), false, "90731", 0).unwrap()[0].id;
    let new_asset = reopened
        .assets(new_id)
        .unwrap()
        .into_iter()
        .find(|a| a.path == image.path)
        .unwrap();
    assert!(new_asset.id > 0);
    assert_eq!(reopened.ocr_get(new_id, new_asset.id).unwrap().text, text);
    // A literal filename left in the document must not keep OCR searchable
    // or export it as metadata for a removed image.
    db.edit(
        id,
        2,
        vec![
            Edit::Delete { index: 1 },
            Edit::Text {
                path: vec![0, 0],
                text: image.path.clone(),
            },
        ],
    )
    .unwrap();
    assert!(db.ocr_get(id, asset).is_err());
    let out = tmp.path().join("deleted");
    db.export_current(1, &out).unwrap();
    assert!(!out.join("assets/ocr-texts.json").exists());
    db.restore(id, 3, 2).unwrap();
    let loaded = db.ocr_get(id, asset).unwrap();
    assert_eq!(loaded.text, text);
    db.ocr_save(id, asset, &loaded.version, "").unwrap();
    assert!(db.list(None, false, "Invoice", 0).unwrap().is_empty());
}

#[test]
fn local_images_never_inherit_or_replace_a_shared_cache_key() {
    let root = tempdir().unwrap();
    let dir = root.path();
    let book = "20261001020000-aaaaaaa";
    let doc = "20261001020000-bbbbbbb";
    let folder = dir.join(book);
    fs::create_dir_all(dir.join("assets")).unwrap();
    fs::create_dir_all(folder.join(".siyuan")).unwrap();
    fs::create_dir_all(folder.join(doc).join("assets")).unwrap();
    fs::write(folder.join(".siyuan/conf.json"), r#"{"name":"本地"}"#).unwrap();
    let source = json!({"Type":"NodeDocument","Spec":"2","ID":doc,"Children":[
        {"Type":"NodeParagraph","Children":[{"Type":"NodeImage","Children":[
            {"Type":"NodeLinkDest","Data":"assets/same.png"}]}]}]});
    fs::write(folder.join(format!("{doc}.sy")), source.to_string()).unwrap();
    fs::write(folder.join(doc).join("assets/same.png"), DATA).unwrap();
    fs::write(dir.join("assets/same.png"), b"other").unwrap();
    let original = br#"{"assets/same.png": "unrelated"}"#;
    fs::write(dir.join("assets/ocr-texts.json"), original).unwrap();
    let db = |dir: &std::path::Path| {
        let mut db = Store::open(":memory:").unwrap();
        let book = db.import_workspace(dir).unwrap().books[0];
        let id = db.tree(book).unwrap()[0].id;
        let asset = db
            .assets(id)
            .unwrap()
            .into_iter()
            .find(|a| a.path == "assets/same.png")
            .unwrap()
            .id;
        (db, book, id, asset)
    };
    {
        let (db, book, id, asset) = db(dir);
        let first = db.ocr_get(id, asset).unwrap();
        assert!(!first.portable);
        assert_eq!(first.text, "");
        db.ocr_save(id, asset, &first.version, "仅本机保存")
            .unwrap();
        assert!(db.list(None, false, "unrelated", 0).unwrap().is_empty());
        assert_eq!(db.list(None, false, "仅本机", 0).unwrap()[0].id, id);
        let tmp = tempdir().unwrap();
        let out = tmp.path().join("export");
        db.export_current(book, &out).unwrap();
        assert_eq!(
            fs::read(out.join("assets/ocr-texts.json")).unwrap(),
            original
        );
    }
    // A damaged optional cache cannot stop an import or be silently replaced.
    fs::rename(folder.join(doc), dir.join("local-copy")).unwrap();
    for value in ["\0hidden".to_owned(), "x".repeat(256 * 1024 + 1)] {
        fs::write(
            dir.join("assets/ocr-texts.json"),
            json!({"assets/same.png":value}).to_string(),
        )
        .unwrap();
        let (db, _, id, asset) = db(dir);
        let prior = db.ocr_get(id, asset).unwrap();
        assert!(
            db.ocr_save(id, asset, &prior.version, "replacement")
                .is_err()
        );
        assert_eq!(db.ocr_get(id, asset).unwrap().version, prior.version);
    }
    // All aliases share one value. Even when the raw text fits, its escaped
    // JSON representation can overflow the native export limit.
    let aliases: serde_json::Map<_, _> = (0..22)
        .map(|i| (format!("assets/same.png?size={i}"), json!("")))
        .collect();
    fs::write(
        dir.join("assets/ocr-texts.json"),
        Value::Object(aliases).to_string(),
    )
    .unwrap();
    {
        let (db, _, id, asset) = db(dir);
        let prior = db.ocr_get(id, asset).unwrap();
        assert!(
            db.ocr_save(id, asset, &prior.version, &"\u{1}".repeat(256 * 1024))
                .is_err()
        );
        assert_eq!(db.ocr_get(id, asset).unwrap().version, prior.version);
    }
    let damaged = br#"{"assets/same.png":"before","assets/same.png":"after"}"#;
    fs::write(dir.join("assets/ocr-texts.json"), damaged).unwrap();
    let (db, book, id, asset) = db(dir);
    let first = db.ocr_get(id, asset).unwrap();
    assert!(first.portable);
    assert!(db.ocr_save(id, asset, &first.version, "write").is_err());
    let tmp = tempdir().unwrap();
    let out = tmp.path().join("damaged");
    db.export_current(book, &out).unwrap();
    assert_eq!(
        fs::read(out.join("assets/ocr-texts.json")).unwrap(),
        damaged
    );
}
