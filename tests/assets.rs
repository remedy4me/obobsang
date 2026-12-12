use obobsang::{Draft, Store, assets::AssetUsage};
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs, path::Path};
use tempfile::tempdir;

fn write(root: &Path, path: &str, content: &[u8]) {
    let f = root.join(path);
    fs::create_dir_all(f.parent().unwrap()).unwrap();
    fs::write(f, content).unwrap();
}
fn doc(root: &Path, book: &str, id: &str, nodes: Value) {
    write(
        root,
        &format!("{book}/.siyuan/conf.json"),
        json!({"name":book}).to_string().as_bytes(),
    );
    write(
        root,
        &format!("{book}/{id}.sy"),
        json!({"Type":"NodeDocument","Spec":"2","ID":id,"Children":nodes})
            .to_string()
            .as_bytes(),
    );
}
fn audit(s: &Store, book: i64) -> BTreeMap<String, AssetUsage> {
    s.asset_usage(book)
        .unwrap()
        .into_iter()
        .map(|a| (a.path.clone(), a))
        .collect()
}

#[test]
fn scans_sibling_notebooks_and_trash_with_asset_priority() {
    let root = tempdir().unwrap();
    let dir = root.path().join("data");
    doc(
        &dir,
        "book",
        "one",
        json!([{"Type":"NodeLinkDest","Data":"assets/x.png"}]),
    );
    doc(
        &dir,
        "other",
        "two",
        json!([{"Type":"NodeTextMark","TextMarkType":"a","TextMarkAHref":"assets/y.png"}]),
    );
    for path in [
        "book/one/assets/x.png",
        "book/assets/x.png",
        "assets/x.png",
        "assets/y.png",
        "other/assets/unlinked.txt",
    ] {
        write(&dir, path, b"test");
    }
    let mut db = Store::open(":memory:").unwrap();
    let imported = db.import_workspace(root.path()).unwrap();
    let book = imported.books[0];
    let other = imported.books[1];
    let id = db.tree(other).unwrap()[0].id;
    db.trash(id, 1, true).unwrap();
    let rows = audit(&db, book);
    assert_eq!(rows.len(), 5);
    assert_eq!(rows["book/one/assets/x.png"].status, "referenced");
    assert_eq!(rows["book/assets/x.png"].status, "unused");
    assert_eq!(rows["assets/x.png"].status, "unused");
    assert_eq!(rows["assets/y.png"].status, "referenced");
    assert_eq!(rows["assets/y.png"].note, Some(id));
    assert_eq!(rows["assets/y.png"].reason, "回收站");
    assert_eq!(rows["other/assets/unlinked.txt"].status, "unused");
    assert_eq!(audit(&db, other).len(), 5);
    assert!(db.asset_usage(1).unwrap().is_empty());
}

#[test]
fn encoded_urls_ambiguous_names_and_legacy_pdf_sidecars() {
    let root = tempdir().unwrap();
    let dir = root.path().join("data");
    doc(
        &dir,
        "book",
        "one",
        json!([
        {"Type":"NodeLinkDest","Data":"./assets/x%20y.pdf?p=2#id"},
        {"Type":"NodeLinkDest","Data":"assets/a%20b.png"},
        {"Type":"NodeVideo","Data":"<video src=\"assets/play.mp4\"></video>"},
        {"Type":"NodeText","Data":"example assets/in-code.bin"},
        {"Type":"NodeTextMark","TextMarkAHref":"assets%2Fonly%20name.png"},
        {"Type":"NodeTextMark","TextMarkFileAnnotationRefID":"assets/report.pdf/annotation"},
        {"Type":"NodeParagraph","Properties":{"title-img":"background-image:url(assets/cover.jpg)"}}]),
    );
    for name in [
        "x y.pdf",
        "x y.pdf.sya",
        "a%20b.png",
        "a b.png",
        "play.mp4",
        "only name.png",
        "in-code.bin",
        "report.pdf",
        "cover.jpg",
        "ocr-texts.json",
        "other.jpg",
    ] {
        write(&dir, &format!("assets/{name}"), b"data");
    }
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(root.path()).unwrap().books[0];
    let rows = audit(&db, book);
    for name in [
        "x y.pdf",
        "play.mp4",
        "only name.png",
        "report.pdf",
        "cover.jpg",
    ] {
        assert_eq!(
            rows[&format!("assets/{name}")].status,
            "referenced",
            "{name}"
        );
    }
    for name in [
        "x y.pdf.sya",
        "a%20b.png",
        "a b.png",
        "in-code.bin",
        "ocr-texts.json",
    ] {
        assert_eq!(
            rows[&format!("assets/{name}")].status,
            "uncertain",
            "{name}"
        );
    }
    assert_eq!(rows["assets/other.jpg"].status, "unused");
}

#[test]
fn preserves_template_and_view_references_even_without_a_visible_view() {
    let root = tempdir().unwrap();
    let dir = root.path().join("data");
    doc(&dir, "book", "one", json!([]));
    for name in ["av.bin", "memo.jpg", "template.png", "free.png"] {
        write(&dir, &format!("assets/{name}"), b"data");
    }
    write(
        &dir,
        "storage/av/av.json",
        json!({"keyValues":[{"values":[
            {"mAsset":[{"content":"assets/av.bin"}]}, {"memo":"assets/memo.jpg"}
        ]}]})
        .to_string()
        .as_bytes(),
    );
    write(&dir, "templates/daily.md", b"![image](assets/template.png)");
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(root.path()).unwrap().books[0];
    let rows = audit(&db, book);
    assert_eq!(rows["assets/av.bin"].status, "referenced");
    assert_eq!(rows["assets/av.bin"].reason, "数据库视图");
    assert_eq!(rows["assets/memo.jpg"].status, "uncertain");
    assert_eq!(rows["assets/template.png"].status, "referenced");
    assert_eq!(rows["assets/template.png"].reason, "模板");
    assert_eq!(rows["assets/free.png"].status, "unused");
}

#[test]
fn single_notebook_or_unreadable_view_prevents_unused_classification() {
    for single in [true, false] {
        let root = tempdir().unwrap();
        let dir = root.path().join("data");
        doc(&dir, "book", "one", json!([]));
        write(&dir, "book/assets/maybe", b"test");
        write(&dir, "storage/av/broken.json", b"{");
        let mut db = Store::open(":memory:").unwrap();
        let src = if single { dir.join("book") } else { dir };
        let book = db.import_workspace(&src).unwrap().books[0];
        assert_eq!(audit(&db, book)["book/assets/maybe"].status, "uncertain");
    }
}

#[test]
fn local_attachments_in_history_are_not_reported_unused_and_scan_is_read_only() {
    let root = tempdir().unwrap();
    let db_path = root.path().join("notes.sqlite");
    let db = Store::open(&db_path).unwrap();
    let id = db
        .create(
            1,
            Draft {
                title: "sample".into(),
                body: "current".into(),
            },
        )
        .unwrap();
    let revision = db.attach(id, 1, "local.txt", b"sample").unwrap();
    db.restore(id, revision, 1).unwrap();
    let before = db.get(id).unwrap();
    let reader = Store::read_only(db_path).unwrap();
    let items = reader.asset_usage(1).unwrap();
    assert_eq!(items.len(), 1);
    assert!(items[0].id < 0);
    assert_eq!(items[0].status, "referenced");
    assert_eq!(items[0].reason, "历史版本");
    assert_eq!(items[0].note, Some(id));
    assert_eq!(items[0].bytes, 6);
    assert_eq!(before.revision, db.get(id).unwrap().revision);
}

#[test]
fn ambiguous_case_and_directory_links_do_not_hide_possible_references() {
    let root = tempdir().unwrap();
    let dir = root.path().join("data");
    doc(
        &dir,
        "book",
        "one",
        json!([
            {"Type":"NodeLinkDest","Data":"assets/report/"},
            {"Type":"NodeLinkDest","Data":"assets/COVER.PNG"}
        ]),
    );
    for name in ["report/section.html", "report/images/logo.jpg", "cover.png"] {
        write(&dir, &format!("assets/{name}"), b"test");
    }
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(&dir).unwrap().books[0];
    let rows = audit(&db, book);
    assert_eq!(rows.len(), 3);
    assert!(rows.values().all(|a| a.status == "uncertain"));
}

#[test]
#[ignore = "requires the original SiYuan guide"]
fn imported_guide_inventory() {
    let mut db = Store::open(":memory:").unwrap();
    let guide = Path::new("../siyuanVIP/app/guide").canonicalize().unwrap();
    let book = db.import_workspace(&guide).unwrap().books[0];
    let rows = db.asset_usage(book).unwrap();
    assert!(rows.iter().any(|a| a.status == "referenced"));
    assert!(
        rows.iter()
            .all(|a| matches!(a.status, "referenced" | "uncertain" | "unused"))
    );
    for state in ["referenced", "uncertain", "unused"] {
        println!(
            "{state} {}",
            rows.iter().filter(|a| a.status == state).count()
        );
    }
}

#[test]
fn assets_embedded_in_the_inline_title_are_linked_not_merely_possible() {
    let root = tempdir().unwrap();
    let dir = root.path().join("data");
    let heading = json!([
        {"Type":"NodeImage","Children":[
            {"Type":"NodeBang"},{"Type":"NodeOpenBracket"},
            {"Type":"NodeLinkText","Data":"标题图片"},{"Type":"NodeCloseBracket"},
            {"Type":"NodeOpenParen"},{"Type":"NodeLinkDest","Data":"assets/cover.png"},
            {"Type":"NodeCloseParen"}]},
        {"Type":"NodeTextMark","TextMarkType":"a","TextMarkAHref":"assets/x.pdf","TextMarkTextContent":"资料"}
    ]);
    doc(&dir, "demo", "article", json!([]));
    let document = json!({"Spec":"7","Type":"NodeDocument","ID":"article","Children":[],
        "DocumentTitle":{"format":"inline-ast","spec":1,"content":heading.to_string()}});
    write(&dir, "demo/article.sy", document.to_string().as_bytes());
    write(&dir, "assets/cover.png", b"png");
    write(&dir, "assets/x.pdf", b"pdf");
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(root.path()).unwrap().books[0];
    let rows = audit(&db, book);
    assert_eq!(rows["assets/cover.png"].status, "referenced");
    assert_eq!(rows["assets/x.pdf"].status, "referenced");
}
