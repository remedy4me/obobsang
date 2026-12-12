use base64::{Engine as _, engine::general_purpose::STANDARD};
use obobsang::{Error, Store, av::CellEdit};
use serde_json::{Value, json};
use std::{fs, path::Path};

const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAMAAAAoyzS7AAAAA1BMVEX///+nxBvIAAAACklEQVQI12NgAAAAAgAB4iG8MwAAAABJRU5ErkJggg==";

fn doc(path: &str) -> Value {
    json!({"id":"a","keyValues":[
        {"key":{"id":"title","type":"block"},"values":[{"type":"block","blockID":"r","isDetached":true,"block":{"id":"r","content":"title"}}]},
        {"key":{"id":"images","type":"mAsset"},"values":[{"type":"mAsset","keyID":"images","blockID":"r","mAsset":[{"type":"file","content":"assets/file.png"},{"type":"image","content":path}]}]}
    ],"views":[{"type":"gallery","id":"g","gallery":{"coverFrom":2,"coverFromAssetKeyID":"images","cardAspectRatio":3,"fields":[{"id":"title"},{"id":"images","hidden":true}]}}]})
}

fn import(db: &mut Store, doc: &Value, scope: &str, assets: &[(&str, &[u8])]) -> i64 {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    for b in ["a", "b"] {
        let meta = root.join(b).join(".siyuan");
        fs::create_dir_all(&meta).unwrap();
        fs::write(meta.join("conf.json"), json!({"name":b}).to_string()).unwrap();
    }
    let dir = root.join(scope).join("storage/av");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("a.json"), doc.to_string()).unwrap();
    for (name, bytes) in assets {
        let file = root.join(name);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, bytes).unwrap();
    }
    let report = db.import_workspace(root).unwrap();
    db.resources(report.books[0])
        .unwrap()
        .into_iter()
        .find(|r| r.path.ends_with("av/a.json"))
        .unwrap()
        .id
}

#[test]
fn hidden_asset_field_is_addressed_by_id_and_revision() {
    let mut db = Store::open(":memory:").unwrap();
    let name = "assets/封 面.PNG";
    let png = STANDARD.decode(PNG).unwrap();
    let mut data = doc(name);
    let config = &mut data["views"][0]["gallery"];
    config["fitImage"] = json!(true);
    config["cardAspectRatioValue"] = json!(1.25);
    let id = import(&mut db, &data, "", &[(name, &png)]);
    let gallery = db.gallery_view(id, "g").unwrap();
    let settings = gallery.gallery.unwrap().cover.unwrap();
    assert!(settings.fit);
    assert_eq!(settings.ratio, 1.25);
    assert!(gallery.rows[0].has_cover);
    assert_eq!(gallery.columns.len(), 1);
    let cover = format!("data:image/png;base64,{PNG}");
    assert_eq!(
        db.gallery_cover(id, 1, "g", "r").unwrap(),
        Some(cover.clone())
    );
    assert_eq!(db.gallery_cover(id, 1, "g", "other").unwrap(), None);
    assert!(db.gallery_cover(id, 1, "wrong", "r").is_err());
    db.save_table(
        id,
        1,
        vec![CellEdit {
            row: "r".into(),
            column: "title".into(),
            text: "new".into(),
        }],
    )
    .unwrap();
    assert!(matches!(
        db.gallery_cover(id, 1, "g", "r"),
        Err(Error::Conflict)
    ));
    assert_eq!(db.gallery_cover(id, 2, "g", "r").unwrap(), Some(cover));
}

#[test]
fn scope_is_bound_to_workspace_and_rejects_ambiguous_assets() {
    let mut db = Store::open(":memory:").unwrap();
    let png = STANDARD.decode(PNG).unwrap();
    let common = ("assets/f.png", png.as_slice());
    let a = ("a/assets/f.png", png.as_slice());
    let b = ("b/assets/f.png", png.as_slice());
    let data = doc("assets/f.png");
    for (scope, assets, ok) in [
        ("", vec![common], true),
        ("", vec![], false),
        ("", vec![a], true),
        ("", vec![a, b], false),
        ("a", vec![b], false),
        ("a", vec![a, b], true),
        ("a", vec![common, a], false),
        ("a", vec![common], true),
        ("", vec![common, b], false),
    ] {
        let id = import(&mut db, &data, scope, &assets);
        assert_eq!(
            db.gallery_cover(id, 1, "g", "r").unwrap().is_some(),
            ok,
            "{scope} {}",
            assets.len()
        );
    }
}

#[test]
fn reject_path_confusion_external_sources_and_invalid_images() {
    let mut db = Store::open(":memory:").unwrap();
    let png = STANDARD.decode(PNG).unwrap();
    for path in [
        "assets/../assets/f.png",
        "/assets/f.png",
        "assets//f.png",
        "assets/f.png?q",
        "assets/f.png#fragment",
        "assets/%66.png",
        "assets\\f.png",
        "https://example.com/assets/f.png",
        "file:///assets/f.png",
        "assets/f.svg",
    ] {
        let id = import(&mut db, &doc(path), "", &[("assets/f.png", &png)]);
        assert!(
            !db.gallery_view(id, "g").unwrap().rows[0].has_cover,
            "{path}"
        );
        assert_eq!(db.gallery_cover(id, 1, "g", "r").unwrap(), None);
    }
    let mut huge = png.clone();
    huge[16..20].copy_from_slice(&8193u32.to_be_bytes());
    for (name, bytes) in [
        ("assets/f.png", b"<svg/>".as_slice()),
        ("assets/f.jpg", &png),
        ("assets/f.png", &huge),
        ("assets/f.png", &vec![0; 2_000_001]),
    ] {
        let id = import(&mut db, &doc(name), "", &[(name, bytes)]);
        assert_eq!(db.gallery_cover(id, 1, "g", "r").unwrap(), None);
    }
}

#[test]
fn reject_duplicate_views_or_cells_or_missing_primary() {
    let mut db = Store::open(":memory:").unwrap();
    let png = STANDARD.decode(PNG).unwrap();
    let assets = [("assets/f.png", png.as_slice())];
    let mut d = doc("assets/f.png");
    let mut copy = d.clone();
    copy["views"]
        .as_array_mut()
        .unwrap()
        .push(d["views"][0].clone());
    let id = import(&mut db, &copy, "", &assets);
    assert!(db.gallery_cover(id, 1, "g", "r").is_err());
    let mut copy = d.clone();
    copy["keyValues"][1]["values"]
        .as_array_mut()
        .unwrap()
        .push(d["keyValues"][1]["values"][0].clone());
    let id = import(&mut db, &copy, "", &assets);
    assert!(db.gallery_cover(id, 1, "g", "r").is_err());
    d["keyValues"][0]["values"] = json!([]);
    let id = import(&mut db, &d, "", &assets);
    assert_eq!(db.gallery_cover(id, 1, "g", "r").unwrap(), None);
}

#[test]
#[ignore = "requires the original SiYuan guide"]
fn guide_covers() {
    let mut db = Store::open(":memory:").unwrap();
    let root = Path::new("../siyuanVIP/app/guide").canonicalize().unwrap();
    let books = db.import_workspace(&root).unwrap().books;
    let mut count = 0;
    for book in books {
        for file in db
            .resources(book)
            .unwrap()
            .into_iter()
            .filter(|f| f.path.contains("/storage/av/") && f.path.ends_with(".json"))
        {
            for view in db.table(file.id).unwrap().galleries {
                let gallery = db.gallery_view(file.id, &view.id).unwrap();
                let settings = gallery.gallery.unwrap().cover.unwrap();
                assert!(!settings.fit);
                assert_eq!(settings.ratio, 0.75);
                for row in gallery.rows {
                    assert!(row.has_cover);
                    let image = db
                        .gallery_cover(file.id, gallery.revision, &view.id, &row.id)
                        .unwrap()
                        .unwrap();
                    assert!(image.starts_with("data:image/jpeg;base64,/9j/"));
                    count += 1;
                }
            }
        }
    }
    assert_eq!(count, 15);
}
#[test]
fn read_only_switches_views_and_detects_concurrent_edits() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("test.sqlite");
    let mut db = Store::open(&file).unwrap();
    let png = STANDARD.decode(PNG).unwrap();
    let mut d = doc("assets/f.png");
    d["views"].as_array_mut().unwrap().push(json!({"id":"off","type":"gallery","gallery":{"coverFrom":0,"coverFromAssetKeyID":"images"}}));
    let id = import(&mut db, &d, "", &[("assets/f.png", &png)]);
    let ro = Store::read_only(file).unwrap();
    assert!(ro.gallery_cover(id, 1, "g", "r").unwrap().is_some());
    assert!(ro.gallery_cover(id, 1, "off", "r").unwrap().is_none());
    assert!(
        ro.gallery_view(id, "off")
            .unwrap()
            .gallery
            .unwrap()
            .cover
            .is_none()
    );
    assert!(ro.gallery_cover(id, 1, "g", "r").unwrap().is_some());
    db.save_table(
        id,
        1,
        vec![CellEdit {
            row: "r".into(),
            column: "title".into(),
            text: "changed".into(),
        }],
    )
    .unwrap();
    assert!(matches!(
        ro.gallery_cover(id, 1, "g", "r"),
        Err(Error::Conflict)
    ));
    assert!(ro.gallery_cover(id, 2, "g", "r").unwrap().is_some());
}

#[test]
fn do_not_substitute_other_images_when_the_first_is_remote() {
    let mut db = Store::open(":memory:").unwrap();
    let png = STANDARD.decode(PNG).unwrap();
    let mut d = doc("https://example.org/p.png");
    d["keyValues"][1]["values"][0]["mAsset"]
        .as_array_mut()
        .unwrap()
        .push(json!({"type":"image","content":"assets/f.png"}));
    let id = import(&mut db, &d, "", &[("assets/f.png", &png)]);
    assert!(!db.gallery_view(id, "g").unwrap().rows[0].has_cover);
    assert!(db.gallery_cover(id, 1, "g", "r").unwrap().is_none());
}
