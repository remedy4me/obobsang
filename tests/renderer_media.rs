use image::{DynamicImage, ImageFormat};
use obobsang::{Store, book_state::Change};
use serde_json::{Value, json};
use std::{fs, io::Cursor, path::Path};

const DOC: &str = "20261027110100-doc0001";
const P: &str = "20261027110101-para001";
const BOX: &str = "20261027110000-box0001";
const PNG: &[u8] = include_bytes!("fixtures/ocr-eng.png");
const OTHER: &[u8] = include_bytes!("fixtures/ocr-mixed.png");
fn doc() -> String {
    json!({"Type":"NodeDocument","ID":DOC,"Spec":"2","Properties":{"id":DOC,"title":"test","type":"doc"},"Children":[
        {"Type":"NodeParagraph","ID":P,"Properties":{"id":P,"updated":"20261027110101"},"Children":[{"Type":"NodeText","Data":"文字"}]}
    ]}).to_string()
}
fn seed(data: &Path) {
    fs::create_dir_all(data.join(BOX).join(".siyuan")).unwrap();
    fs::write(
        data.join(BOX).join(".siyuan/conf.json"),
        r#"{"name":"media","closed":false}"#,
    )
    .unwrap();
    fs::write(data.join(BOX).join(format!("{DOC}.sy")), doc()).unwrap();
}
fn open() -> (Store, i64) {
    let mut db = Store::open(":memory:").unwrap();
    let id = db.import(1, vec![doc()]).unwrap()[0];
    (db, id)
}
fn encode(fmt: ImageFormat) -> Vec<u8> {
    let mut bytes = Cursor::new(vec![]);
    DynamicImage::new_rgb8(3, 4)
        .write_to(&mut bytes, fmt)
        .unwrap();
    bytes.into_inner()
}
fn upload(db: &Store) -> String {
    let value = db
        .renderer_upload(DOC, vec![("image.png".into(), PNG.to_owned())])
        .unwrap();
    value["data"]["succMap"]["image.png"]
        .as_str()
        .unwrap()
        .to_owned()
}
fn dom(db: &Store) -> String {
    db.api("/api/block/getBlockDOM", &json!({"id":P}))["data"]["dom"]
        .as_str()
        .unwrap()
        .to_owned()
}
fn paste(path: &str) -> String {
    format!(
        r##"<span contenteditable="false" data-type="img" class="img"><span> </span><span><span class="protyle-action protyle-icons"><span class="protyle-icon protyle-icon--only"><svg><use xlink:href="#iconMore"></use></svg></span></span><img src="{path}" data-src="{path}" alt="image" /><span class="protyle-action__drag"></span><span class="protyle-action__title"></span></span><span> </span></span>"##
    )
}
fn batch(html: &str, old: &str) -> Value {
    json!({"app":"test","session":"paste","reqId":1721192242354i64,"transactions":[
        {"doOperations":[{"action":"update","id":P,"data":html}],
        "undoOperations":[{"action":"update","id":P,"data":old}]}]})
}
#[test]
fn paste_multiple_inline_images() {
    for separator in ["\n", "<br>", "", "\n\n"] {
        let (db, row) = open();
        let result = db
            .renderer_upload(
                DOC,
                vec![
                    ("image.png".into(), PNG.to_vec()),
                    ("image.png".into(), OTHER.to_vec()),
                ],
            )
            .unwrap();
        let paths = &result["data"]["succFiles"];
        let a = paths[0]["path"].as_str().unwrap();
        let b = paths[1]["path"].as_str().unwrap();
        let old = dom(&db);
        let new = old.replace("文字", &format!("左{}{separator}{}右", paste(a), paste(b)));
        db.renderer_transactions_for(row, &batch(&new, &old), 1)
            .unwrap();
        let saved = dom(&db);
        assert_eq!(saved.matches("<img ").count(), 2);
        assert!(saved.find(a).unwrap() < saved.find(b).unwrap());
        assert_eq!(
            saved.matches('\n').count() - old.matches('\n').count(),
            if separator == "<br>" {
                1
            } else {
                separator.len()
            }
        );
    }
}
#[test]
fn asset_formats_require_full_decode_and_matching_extension() {
    let (db, _) = open();
    for (suffix, kind) in [
        ("png", ImageFormat::Png),
        ("jpg", ImageFormat::Jpeg),
        ("gif", ImageFormat::Gif),
        ("webp", ImageFormat::WebP),
    ] {
        let name = format!("截图 1.{suffix}");
        let bytes = encode(kind);
        let wrong_ext = if suffix == "png" {
            "file.jpg"
        } else {
            "file.png"
        };
        let result = db
            .renderer_upload(
                DOC,
                vec![
                    (name.clone(), bytes.clone()),
                    (name.clone(), bytes[..bytes.len() / 2].to_vec()),
                    (wrong_ext.into(), bytes.clone()),
                ],
            )
            .unwrap();
        let data = &result["data"];
        assert_eq!(result["code"], 0);
        assert_eq!(data["errFiles"], json!([name, wrong_ext]), "{result}");
        let path = data["succMap"][&name].as_str().unwrap();
        assert_eq!(
            db.renderer_asset(path).unwrap(),
            (kind.to_mime_type().into(), bytes)
        );
        assert_eq!(data["failedFiles"][0]["index"], 1);
    }
    let mut anim = vec![];
    {
        let mut encoder = image::codecs::gif::GifEncoder::new(&mut anim);
        for _ in 0..2 {
            encoder
                .encode_frame(image::Frame::new(image::RgbaImage::new(1, 1)))
                .unwrap();
        }
    }
    assert_eq!(
        db.renderer_upload(DOC, vec![("anim.gif".into(), anim)])
            .unwrap()["data"]["succFiles"],
        json!([])
    );
}
#[test]
fn native_upload_keeps_duplicate_indexes_deduplicates_and_never_changes_revision() {
    let (db, row) = open();
    let files = vec![
        ("image.png".into(), PNG.to_vec()),
        ("image.png".into(), OTHER.to_vec()),
    ];
    let result = db.renderer_upload(DOC, files).unwrap();
    let paths = &result["data"]["succFiles"];
    assert_eq!(paths[0]["index"], 0);
    assert_eq!(paths[1]["index"], 1);
    assert_ne!(paths[0]["path"], paths[1]["path"]);
    assert_eq!(result["data"]["succMap"]["image.png"], paths[1]["path"]);
    assert_eq!(result["data"]["failedFiles"], json!([]));
    assert!(result["data"]["errFiles"].is_null());
    assert_eq!(upload(&db), paths[0]["path"]);
    let name = paths[0]["path"]
        .as_str()
        .unwrap()
        .strip_prefix("assets/")
        .unwrap();
    let same = db
        .renderer_upload(DOC, vec![(name.into(), PNG.to_vec())])
        .unwrap();
    assert_eq!(same["data"]["succFiles"][0]["path"], paths[0]["path"]);
    assert_eq!(db.assets(row).unwrap().len(), 2);
    assert_eq!(db.get(row).unwrap().revision, 1);
    assert!(db.history(row).unwrap().is_empty());
    assert!(db.renderer_upload("", vec![]).is_err());
    for name in [
        "../escape.png",
        "test.svg",
        "../assets/www.html",
        "\\\\host.png",
        "a%2Fb.png",
        "a\" onerror=\"x.png",
    ] {
        assert!(
            db.renderer_upload(
                DOC,
                vec![
                    ("ok.png".into(), PNG.to_owned()),
                    (name.into(), OTHER.to_owned())
                ]
            )
            .is_err()
        );
    }
    assert_eq!(db.assets(row).unwrap().len(), 2);
    db.trash(row, 1, true).unwrap();
    assert!(db.renderer_upload(DOC, vec![]).is_err());
    assert!(
        db.renderer_asset(paths[0]["path"].as_str().unwrap())
            .is_err()
    );
}
#[test]
fn renderer_paste_round_trip_undo_and_reject_forged_image_markup() {
    let (mut db, row) = open();
    let src = upload(&db);
    let old = dom(&db);
    let picture = paste(&src);
    let new = old.replace("文字", &picture);
    let alien = db
        .import(
            1,
            vec![
                doc()
                    .replace(DOC, "20261027110100-doc9999")
                    .replace(P, "20261027110101-par9999"),
            ],
        )
        .unwrap()[0];
    db.attach(alien, 1, "secret.png", PNG).unwrap();
    let other = db.assets(alien).unwrap().remove(0).path;
    for variant in [
        new.replace("data-src=", "onerror=\"x\" data-src="),
        new.replace(&src, "assets/missing.png"),
        new.replace(&src, "https://invalid.example/a.png"),
        new.replace(&src, &other),
        new.replacen(&src, "assets/unrelated.png", 1),
        new.replace("#iconMore", "javascript:alert(1)"),
        new.replace("<img ", "<img style=\"width:1px;background:url(bad)\" "),
    ] {
        assert!(
            db.renderer_transactions_for(row, &batch(&variant, &old), 1)
                .is_err(),
            "{variant}"
        );
    }
    assert!(db.history(row).unwrap().is_empty());
    let (_, rev) = db
        .renderer_transactions_for(row, &batch(&new, &old), 1)
        .unwrap();
    assert_eq!(rev, 2);
    let saved = dom(&db);
    assert!(saved.contains("loading=\"lazy\""));
    assert_eq!(
        db.document(row, rev).unwrap()["Children"][0]["Children"][1]["Type"],
        "NodeImage"
    );
    assert!(
        db.renderer_transactions_for(row, &batch(&new, &old), 1)
            .is_err()
    );
    let key = json!({"app":"test","session":"paste","rootID":DOC});
    let (reply, undo) = db
        .renderer_history_for(row, "/api/transactions/undo", &key, rev)
        .unwrap();
    assert_ne!(reply["data"]["failed"], true, "{reply}");
    assert_eq!(dom(&db), old);
    let (_, redo) = db
        .renderer_history_for(row, "/api/transactions/redo", &key, undo)
        .unwrap();
    assert_eq!(dom(&db), saved);
    let edit = saved.replace(
        "contenteditable=\"true\" spellcheck=\"false\">",
        "contenteditable=\"true\" spellcheck=\"false\">前文",
    );
    db.renderer_transactions_for(row, &batch(&edit, &saved), redo)
        .unwrap();
    assert!(dom(&db).contains("前文"));
    assert_eq!(db.renderer_asset(&src).unwrap().1, PNG);
}
#[test]
fn read_only_lookup_respects_import_scope_ambiguity_and_closed_books() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let path = root.join("store.db");
    let mut db = Store::open(&path).unwrap();
    let first = root.join("first");
    seed(&first);
    for rel in [
        "assets/global.png",
        &format!("{BOX}/assets/book.png"),
        &format!("{BOX}/{DOC}/assets/local.png"),
        "assets/bad.jpg",
        "storage/secret/assets/private.png",
    ] {
        let file = first.join(rel);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, PNG).unwrap();
    }
    let book = db.import_workspace(&first).unwrap().books[0];
    let reader = Store::read_only(&path).unwrap();
    for valid in ["assets/global.png", "assets/book.png", "assets/local.png"] {
        assert_eq!(reader.renderer_asset(valid).unwrap().1, PNG)
    }
    for invalid in [
        "assets/private.png",
        "assets/bad.jpg",
        "/assets/global.png",
        "https://invalid.example/test.jpg",
        "assets/../assets/global.png",
        "assets/%2e%2e/assets/global.png",
        "assets/global.png?box=1",
        "assets/sub\\path.png",
    ] {
        assert!(reader.renderer_asset(invalid).is_err(), "{invalid}");
    }
    let second = root.join("second");
    seed(&second);
    let other_doc = "20261027110100-doc0002";
    let file = second.join(BOX).join(format!("{DOC}.sy"));
    fs::rename(&file, second.join(BOX).join(format!("{other_doc}.sy"))).unwrap();
    fs::write(
        second.join(BOX).join(format!("{other_doc}.sy")),
        doc().replace(DOC, other_doc),
    )
    .unwrap();
    fs::create_dir_all(second.join("assets")).unwrap();
    fs::write(second.join("assets/global.png"), OTHER).unwrap();
    db.import_workspace(&second).unwrap();
    assert!(reader.renderer_asset("assets/global.png").is_err());
    assert!(db.renderer_upload(P, vec![]).is_err());
    db.change_book(book, &db.book_catalog().unwrap().stamp, Change::Close)
        .unwrap();
    assert!(reader.renderer_asset("assets/global.png").is_err());
    assert!(reader.renderer_asset("assets/local.png").is_err());
}

#[test]
#[ignore = "requires the SiYuan kernel, app sources and Node.js"]
fn renderer_upload_and_paste_native() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    seed(&root.join("workspace/data"));
    let (db, row) = open();
    let response = db
        .renderer_upload(
            DOC,
            vec![
                ("image.png".into(), PNG.to_owned()),
                ("image.png".into(), OTHER.to_owned()),
            ],
        )
        .unwrap();
    let picture = paste(response["data"]["succFiles"][0]["path"].as_str().unwrap());
    let old = dom(&db);
    db.renderer_transactions_for(row, &batch(&old.replace("文字", &picture), &old), 1)
        .unwrap();
    fs::write(
        root.join("rust.json"),
        json!({"response":response,"image":picture,"dom":dom(&db)}).to_string(),
    )
    .unwrap();
    assert!(
        std::process::Command::new("python3")
            .args(["-B", "tests/renderer_media_native.py"])
            .arg(root)
            .status()
            .unwrap()
            .success()
    );
}

#[test]
fn new_assets_are_exported_once_only_in_the_current_workspace_and_survive_reimport() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let input = root.join("in");
    let snapshot = root.join("original");
    let current = root.join("current");
    seed(&input);
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(&input).unwrap().books[0];
    let row = db.tree(book).unwrap()[0].id;
    let path = upload(&db);
    let original = dom(&db);
    let inserted = original.replace("文字", &format!("文字{}", paste(&path)));
    db.renderer_transactions_for(row, &batch(&inserted, &original), 1)
        .unwrap();
    db.export_snapshot(book, &snapshot).unwrap();
    db.export_current(book, &current).unwrap();
    assert!(!snapshot.join(BOX).join(&path).exists());
    assert_eq!(
        fs::read_to_string(snapshot.join(BOX).join(format!("{DOC}.sy"))).unwrap(),
        doc()
    );
    assert_eq!(fs::read(current.join(BOX).join(&path)).unwrap(), PNG);
    assert!(!current.join(&path).exists());
    let mut restored = Store::open(":memory:").unwrap();
    restored.import_workspace(&current).unwrap();
    assert_eq!(restored.renderer_asset(&path).unwrap().1, PNG);
    assert_eq!(dom(&db), dom(&restored));
}
