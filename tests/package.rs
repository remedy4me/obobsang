#[path = "support/pdf.rs"]
mod support;
use obobsang::{Draft, Store};
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};
use tempfile::tempdir;

const BOX: &str = "20261027110000-box0001";
const DOC: &str = "20261027110100-doc0001";
const CHILD: &str = "20261027110200-child01";
const BLOCK: &str = "20261027110300-para001";
const AV: &str = "20261027110400-table01";
const PDF: &str = "assets/notes-20261027111000-notes01.pdf";
fn put(root: &Path, path: &str, bytes: impl AsRef<[u8]>) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap()
}
fn doc(id: &str, title: &str, children: Value) -> Value {
    json!({"ID":id,"Spec":"2","Type":"NodeDocument","Properties":{"id":id,"title":title,"type":"doc","updated":&id[..14]},"Children":children})
}
fn seed(root: &Path) {
    let book = root.join(BOX);
    put(
        &book,
        ".siyuan/conf.json",
        r#"{"name":"交换测试","closed":false,"sort":6,"private":"never","refCreateSaveBox":"not-shared"}"#,
    );
    put(
        &book,
        ".siyuan/sort.json",
        json!({DOC:9,CHILD:3}).to_string(),
    );
    let para = json!({"ID":BLOCK,"Type":"NodeParagraph","Properties":{"id":BLOCK,"updated":&BLOCK[..14]},"Children":[
        {"Type":"NodeText","Data":"正文内容 "},{"Type":"NodeTextMark","TextMarkType":"a","TextMarkTextContent":"PDF","TextMarkAHref":PDF}]});
    let table = json!({"ID":"20261027110500-block01","Type":"NodeAttributeView","AttributeViewID":AV,"AttributeViewType":"table",
        "Properties":{"id":"20261027110500-block01","updated":"20261027110500","custom-sy-av-view":"20261027110600-view001"}});
    put(
        &book,
        &format!("{DOC}.sy"),
        doc(DOC, "根文档", json!([para, table])).to_string(),
    );
    put(&book,&format!("{DOC}/{CHILD}.sy"),doc(CHILD,"子文档",json!([{"ID":"20261027110800-para003","Type":"NodeParagraph","Properties":{"id":"20261027110800-para003","updated":"20261027110800"}}])).to_string());
    put(root, PDF, support::fixture());
    put(root, &format!("{PDF}.sya"), b"{}");
    put(root, "assets/unrelated.txt", b"do not share");
    let key = "20261027110700-title01";
    let item = "20261027110800-row0001";
    let view = "20261027110600-view001";
    put(root,&format!("storage/av/{AV}.json"),json!({"spec":8,"id":AV,"name":"原版表格","viewID":view,
        "keyValues":[{"key":{"id":key,"name":"标题","type":"block"},"values":[{"type":"block","id":"20261027110900-cell001","keyID":key,"blockID":item,"isDetached":true,"block":{"content":"一条记录"}}]}],
        "views":[{"id":view,"name":"表格","type":"table","itemIds":[item],"table":{"columns":[{"id":key,"width":"250px"}]}}]}).to_string());
}
fn packages(root: &Path) -> Store {
    let input = root.join("seed");
    seed(&input);
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(&input).unwrap().books[0];
    let id = db
        .tree(book)
        .unwrap()
        .into_iter()
        .find(|e| e.parent.is_none())
        .unwrap()
        .id;
    let revision = db.attach(id, 1, "hello.txt", b"new attachment").unwrap();
    let av = db
        .resources(book)
        .unwrap()
        .into_iter()
        .find(|r| r.path.ends_with(&format!("/{AV}.json")))
        .unwrap();
    let table = db.table(av.id).unwrap();
    db.save_table(
        av.id,
        table.revision,
        vec![obobsang::av::CellEdit {
            column: "20261027110700-title01".into(),
            row: "20261027110800-row0001".into(),
            text: "当前记录".into(),
        }],
    )
    .unwrap();
    db.create(
        book,
        Draft {
            title: "新建".into(),
            body: "新文件".into(),
        },
    )
    .unwrap();
    db.ensure_notebook_document(book).unwrap();
    let path = root.join("book.sy.zip");
    db.export_sy_package(book, None, &path).unwrap();
    let original = fs::read(&path).unwrap();
    assert!(db.export_sy_package(book, None, &path).is_err());
    assert_eq!(fs::read(&path).unwrap(), original);
    let path = root.join("tree.sy.zip");
    assert!(
        db.export_sy_package(book, Some((id, revision - 1)), &path)
            .is_err()
    );
    assert!(!path.exists());
    db.export_sy_package(book, Some((id, revision)), &path)
        .unwrap();
    db
}

#[test]
fn current_notebook_and_tree_round_trip_without_unrelated_data() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    let mut same = packages(root);
    for name in ["book", "tree"] {
        let archive = root.join(format!("{name}.sy.zip"));
        assert!(same.import_sy_package(&archive).is_err());
        let mut db = Store::open(":memory:").unwrap();
        let report = db.import_sy_package(&archive).unwrap();
        assert_eq!(report.notes, if name == "book" { 4 } else { 2 });
        let book = report.books[0];
        let notes = db.tree(book).unwrap();
        let parent = notes.iter().find(|n| n.title == "根文档").unwrap();
        assert_eq!(parent.position, 9);
        let child = notes.iter().find(|n| n.title == "子文档").unwrap();
        assert_eq!((child.parent, child.position), (Some(parent.id), 3));
        assert_eq!(notes.iter().any(|e| e.notebook_document), name == "book");
        let resources = db.resources(book).unwrap();
        for expected in [PDF, &format!("{PDF}.sya"), &format!("storage/av/{AV}.json")] {
            assert!(
                resources.iter().any(|r| r.path == expected),
                "{expected} {resources:?}"
            );
        }
        assert!(!resources.iter().any(|r| r.path.contains("unrelated")));
        let new = resources.iter().find(|r| r.path.ends_with(".txt")).unwrap();
        assert_eq!(db.asset_bytes(new.id).unwrap(), b"new attachment");
        assert!(db.import_sy_package(&archive).is_err());
        assert_eq!(db.book_catalog().unwrap().books.len(), 2);
        if name == "book" {
            let original = root.join("original");
            db.export_snapshot(book, &original).unwrap();
            let conf: Value = serde_json::from_slice(
                &fs::read(original.join(BOX).join(".siyuan/conf.json")).unwrap(),
            )
            .unwrap();
            assert_eq!(conf["closed"], true);
            assert_eq!(conf["sort"], 0);
            assert!(conf.get("private").is_none());
            assert_eq!(conf["refCreateSaveBox"], "");
            assert!(
                !db.book_catalog()
                    .unwrap()
                    .books
                    .iter()
                    .find(|b| b.id == book)
                    .unwrap()
                    .closed
            );
        }
    }
}

#[test]
#[ignore = "Requires a local SiYuan kernel and application assets"]
fn native_package_interop() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    packages(root);
    assert!(
        Command::new("python3")
            .arg("tests/package_native.py")
            .arg(root)
            .status()
            .unwrap()
            .success()
    );
    for name in ["book", "tree"] {
        let mut db = Store::open(":memory:").unwrap();
        let output = root.join(format!("native-{name}.sy.zip"));
        let report = db.import_sy_package(&output).unwrap();
        let book = report.books[0];
        let tree = db.tree(book).unwrap();
        let parent = tree.iter().find(|n| n.title == "根文档").unwrap();
        assert!(
            tree.iter()
                .any(|n| n.parent == Some(parent.id) && n.title == "子文档")
        );
        assert_eq!(tree.iter().any(|n| n.title == "新建"), name == "book");
        let resources = db.resources(book).unwrap();
        for suffix in [".txt", ".pdf", ".pdf.sya"] {
            assert!(
                resources.iter().any(|r| r.path.ends_with(suffix)),
                "{suffix} {resources:?}"
            );
        }
        assert!(resources.iter().any(|r| r.path.starts_with("storage/av/")));
        db.export_sy_package(book, None, &root.join(format!("again-{name}.sy.zip")))
            .unwrap();
    }
}
use std::io::{Cursor, Write};
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

fn zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut writer = ZipWriter::new(Cursor::new(vec![]));
    for &(path, bytes) in entries {
        writer
            .start_file(
                path,
                SimpleFileOptions::default().compression_method(CompressionMethod::Stored),
            )
            .unwrap();
        writer.write_all(bytes).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

const CONF: &str = "root/.siyuan/conf.json";
const NAME: &[u8] = br#"{"name":"Valid"}"#;
fn offset(raw: &[u8], key: &[u8]) -> usize {
    raw.windows(key.len()).position(|s| s == key).unwrap()
}
fn reject(bytes: &[u8]) {
    let temp = tempdir().unwrap();
    let path = temp.path().join("bad.sy.zip");
    fs::write(&path, bytes).unwrap();
    let mut db = Store::open(":memory:").unwrap();
    let stamp = db.book_catalog().unwrap().stamp;
    assert!(
        db.import_sy_package(&path).is_err(),
        "unexpected success for {:?}",
        &bytes[..bytes.len().min(120)]
    );
    assert_eq!(db.book_catalog().unwrap().stamp, stamp);
    assert_eq!(fs::read(path).unwrap(), bytes);
}

#[test]
fn ambiguous_paths_links_and_colliding_ids_fail_the_entire_import() {
    for path in [
        "root/assets/../../../evil",
        "root/assets/../bad",
        "root/assets//abc",
        "root/assets/x:y",
        "root/assets/CON.txt",
        "root/assets/back\\slash",
        "root/assets/./y",
        "/root/assets/z",
        "other/assets/z",
        "root/plugins/a",
        "root/assets/abc.",
    ] {
        reject(&zip(&[(CONF, NAME), (path, b"untrusted")]));
    }
    for second in ["root/assets/Foo", "root/assets/foo/bar", "root/Assets/bar"] {
        reject(&zip(&[
            (CONF, NAME),
            ("root/assets/foo", b"1"),
            (second, b"2"),
        ]));
    }
    let path = format!("root/{DOC}.sy");
    let child = format!("root/{CHILD}.sy");
    let p = json!({"ID":BLOCK,"Type":"NodeParagraph","Properties":{"id":BLOCK}});
    let first = doc(DOC, "A", json!([p])).to_string();
    let second = doc(CHILD, "B", json!([p])).to_string();
    reject(&zip(&[
        (&path, first.as_bytes()),
        (&child, second.as_bytes()),
    ]));
    reject(&zip(&[(
        &path,
        doc(DOC, "A", json!([p, p])).to_string().as_bytes(),
    )]));
    reject(&zip(&[(&child, first.as_bytes())]));
    reject(&zip(&[(CONF, br#"{"name":"x","name":"y"}"#)]));
    reject(&zip(&[(CONF, br#"{"name":"x","encrypted":true}"#)]));
    reject(&zip(&[
        (CONF, NAME),
        (
            "root/.siyuan/boxDoc.json",
            json!({"spec":1,"boxDocID":DOC}).to_string().as_bytes(),
        ),
        (&path, first.as_bytes()),
    ]));
    reject(&zip(&[
        (CONF, NAME),
        (&format!("root/storage/av/{AV}.json"), br#"{"id":"wrong"}"#),
    ]));
    let mut link = zip(&[(CONF, NAME)]);
    let index = offset(&link, b"PK\x01\x02");
    link[index + 5] = 3;
    link[index + 38..index + 42].copy_from_slice(&(0o120777u32 << 16).to_le_bytes());
    reject(&link);
    let tmp = tempdir().unwrap();
    let file = tmp.path().join("original.sy.zip");
    fs::write(&file, zip(&[(CONF, NAME)])).unwrap();
    #[cfg(unix)]
    {
        let path = tmp.path().join("link.sy.zip");
        std::os::unix::fs::symlink(&file, &path).unwrap();
        let mut db = Store::open(":memory:").unwrap();
        assert!(db.import_sy_package(&path).is_err());
        assert!(db.export_sy_package(1, None, &path).is_err());
    }
}

#[test]
fn corrupt_headers_overlaps_descriptors_crc_and_bombs_are_refused() {
    let raw = zip(&[
        (CONF, NAME),
        ("root/assets/1", b"a"),
        ("root/assets/2", b"b"),
    ]);
    let c = offset(&raw, b"PK\x01\x02");
    let end = offset(&raw, b"PK\x05\x06");
    for index in [
        0,
        6,
        30,
        offset(&raw, NAME) + 4,
        c + 8,
        c + 16,
        c + 24,
        c + 42,
        end + 10,
        end + 16,
    ] {
        let mut bad = raw.clone();
        bad[index] ^= 1;
        reject(&bad);
    }
    for index in [c + 24, c + 42, end + 16] {
        let mut bad = raw.clone();
        bad[index..index + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        reject(&bad);
    }
    let mut bad = raw.clone();
    let mut central = raw
        .windows(4)
        .enumerate()
        .filter(|(_, x)| *x == b"PK\x01\x02")
        .map(|(i, _)| i);
    let first = central.next().unwrap();
    let second = central.next().unwrap();
    bad[second + 42..second + 46].copy_from_slice(&raw[first + 42..first + 46]);
    reject(&bad);
    let mut bad = raw.clone();
    for (i, _) in raw
        .windows(13)
        .enumerate()
        .filter(|(_, x)| *x == b"root/assets/2")
    {
        bad[i + 12] = b'1'
    }
    reject(&bad);
    let mut stream = Vec::new();
    {
        let mut zip = ZipWriter::new_stream(&mut stream);
        zip.start_file(
            CONF,
            SimpleFileOptions::default().compression_method(CompressionMethod::Deflated),
        )
        .unwrap();
        zip.write_all(NAME).unwrap();
        zip.finish().unwrap();
    }
    let tmp = tempdir().unwrap();
    let source = tmp.path().join("stream.sy.zip");
    fs::write(&source, &stream).unwrap();
    Store::open(":memory:")
        .unwrap()
        .import_sy_package(&source)
        .unwrap();
    let descriptor = offset(&stream, b"PK\x07\x08");
    for n in [0, 4, 8, 12] {
        let mut bad = stream.clone();
        bad[descriptor + n] ^= 1;
        reject(&bad);
    }
    let mut bomb = ZipWriter::new(Cursor::new(vec![]));
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    bomb.start_file(CONF, options).unwrap();
    bomb.write_all(NAME).unwrap();
    bomb.start_file("root/assets/zeros", options).unwrap();
    bomb.write_all(&vec![0; 2 * 1024 * 1024]).unwrap();
    reject(&bomb.finish().unwrap().into_inner());
}
#[test]
fn latest_pdf_annotations_are_included_without_copying_other_files() {
    if !["pdfinfo", "pdftoppm", "pdftotext", "prlimit"]
        .iter()
        .all(|s| Path::new("/usr/bin").join(s).is_file())
    {
        return;
    }
    let temp = tempdir().unwrap();
    let root = temp.path();
    let source = root.join("seed");
    seed(&source);
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(&source).unwrap().books[0];
    let note = db
        .tree(book)
        .unwrap()
        .into_iter()
        .find(|e| e.parent.is_none())
        .unwrap()
        .id;
    let asset = db
        .assets(note)
        .unwrap()
        .into_iter()
        .find(|a| a.path == PDF)
        .unwrap()
        .id;
    let input = db.pdf_input(note, 1, asset).unwrap();
    let page = input.render(1, None).unwrap();
    let change = input
        .prepare(
            &page.version,
            obobsang::pdf::Edit::Add {
                page: 1,
                rects: vec![[0.2, 0.2, 0.6, 0.4]],
                area: false,
                text: "压缩包批注".into(),
                color: 1,
                note: None,
            },
        )
        .unwrap();
    db.pdf_commit(change).unwrap();
    let path = root.join("annotated.sy.zip");
    db.export_sy_package(book, None, &path).unwrap();
    let mut copy = Store::open(":memory:").unwrap();
    let book = copy.import_sy_package(&path).unwrap().books[0];
    let note = copy
        .tree(book)
        .unwrap()
        .into_iter()
        .find(|e| e.parent.is_none())
        .unwrap()
        .id;
    let pdf = copy
        .assets(note)
        .unwrap()
        .into_iter()
        .find(|a| a.path == PDF)
        .unwrap()
        .id;
    let result = copy
        .pdf_input(note, 1, pdf)
        .unwrap()
        .render(1, None)
        .unwrap();
    assert_eq!(result.annotations[0].content, "压缩包批注");
    assert_eq!(fs::read(source.join(format!("{PDF}.sya"))).unwrap(), b"{}");
}

#[test]
fn independent_books_closed_state_and_scope_protection() {
    let temp = tempdir().unwrap();
    let db = Store::open(":memory:").unwrap();
    let book = db.add_book("本机").unwrap();
    let other = db.add_book("其它").unwrap();
    let path = temp.path().join("local.sy.zip");
    let note = db
        .create(
            book,
            Draft {
                title: "本机标题".into(),
                body: "正文".into(),
            },
        )
        .unwrap();
    let removed = db
        .create(
            book,
            Draft {
                title: "不含回收站".into(),
                body: String::new(),
            },
        )
        .unwrap();
    db.trash(removed, 1, true).unwrap();
    assert!(db.export_sy_package(other, Some((note, 1)), &path).is_err());
    assert!(
        db.export_sy_package(book, Some((removed, 2)), &path)
            .is_err()
    );
    db.export_sy_package(book, None, &path).unwrap();
    let mut fresh = Store::open(":memory:").unwrap();
    let imported = fresh.import_sy_package(&path).unwrap();
    assert_eq!(imported.notes, 1);
    assert_eq!(fresh.tree(imported.books[0]).unwrap()[0].title, "本机标题");
    db.change_book(
        book,
        &db.book_catalog().unwrap().stamp,
        obobsang::book_state::Change::Close,
    )
    .unwrap();
    let blocked = temp.path().join("closed.sy.zip");
    assert!(db.export_sy_package(book, None, &blocked).is_err());
    assert!(!blocked.exists());
}
#[test]
fn linked_databases_cycles_and_asset_scope_are_checked_without_following_plain_text() {
    let tmp = tempdir().unwrap();
    let root = tmp.path().join("data");
    seed(&root);
    let other = "20261027111200-table02";
    let av = root.join(format!("storage/av/{AV}.json"));
    let mut value: Value = serde_json::from_slice(&fs::read(&av).unwrap()).unwrap();
    value["keyValues"]
        .as_array_mut()
        .unwrap()
        .push(json!({"key":{"type":"relation","relation":{"avID":other}}}));
    fs::write(av, value.to_string()).unwrap();
    put(&root,&format!("storage/av/{other}.json"),json!({"id":other,"keyValues":[
        {"key":{"type":"relation","relation":{"avID":AV}}},
        {"key":{"type":"mAsset"},"values":[{"mAsset":[{"content":"assets/with%20space.png?x=1"}]}]},
        {"key":{"type":"block"},"values":[{"block":{"rich":{"spec":1,"format":"kramdown","content":"[资源](assets/linked.txt)"},"content":"assets/private.txt"}}]}
    ]}).to_string());
    put(&root, "assets/private.txt", b"do not include");
    put(&root, "assets/with space.png", b"image");
    put(&root, "assets/linked.txt", b"attached");
    let mut source = Store::open(":memory:").unwrap();
    let book = source.import_workspace(&root).unwrap().books[0];
    let zip = tmp.path().join("linked.sy.zip");
    source.export_sy_package(book, None, &zip).unwrap();
    let mut copy = Store::open(":memory:").unwrap();
    let imported = copy.import_sy_package(&zip).unwrap().books[0];
    let resources = copy.resources(imported).unwrap();
    assert!(resources.iter().any(|r| r.path == "assets/with space.png"));
    assert!(resources.iter().any(|r| r.path == "assets/linked.txt"));
    assert!(!resources.iter().any(|r| r.path == "assets/private.txt"));
    assert_eq!(
        resources
            .iter()
            .filter(|r| r.path.starts_with("storage/av/"))
            .count(),
        2
    );
    put(&root, "assets/with%20space.png", b"ambiguous");
    let mut duplicate = Store::open(":memory:").unwrap();
    let book = duplicate.import_workspace(&root).unwrap().books[0];
    let blocked = tmp.path().join("ambiguous.sy.zip");
    assert!(duplicate.export_sy_package(book, None, &blocked).is_err());
    assert!(!blocked.exists());
}

#[test]
fn two_documents_with_distinct_local_assets_cannot_flatten_to_the_same_name() {
    let tmp = tempdir().unwrap();
    let root = tmp.path().join("data");
    seed(&root);
    let other = doc(
        CHILD,
        "子文档",
        json!([{"Type":"NodeParagraph","ID":"20261027111600-para009","Children":[{"Type":"NodeTextMark","TextMarkType":"a","TextMarkAHref":PDF,"TextMarkTextContent":"Local"}]}]),
    );
    put(&root, &format!("{BOX}/{DOC}/{CHILD}.sy"), other.to_string());
    put(&root, &format!("{BOX}/{DOC}/{PDF}"), b"parent asset");
    put(&root, &format!("{BOX}/{DOC}/{CHILD}/{PDF}"), b"child asset");
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(&root).unwrap().books[0];
    let output = tmp.path().join("share.sy.zip");
    assert!(db.export_sy_package(book, None, &output).is_err());
    assert!(!output.exists());
    let child = db
        .tree(book)
        .unwrap()
        .into_iter()
        .find(|n| n.title == "子文档")
        .unwrap();
    db.export_sy_package(book, Some((child.id, 1)), &output)
        .unwrap();
    let mut copy = Store::open(":memory:").unwrap();
    let book = copy.import_sy_package(&output).unwrap().books[0];
    let assets = copy.resources(book).unwrap();
    let asset = assets.iter().find(|a| a.path == PDF).unwrap();
    assert_eq!(copy.asset_bytes(asset.id).unwrap(), b"child asset");
    assert!(!assets.iter().any(|a| a.path.ends_with(".sya")));
    assert!(copy.tree(book).unwrap()[0].parent.is_none());
}

#[test]
fn collision_with_an_existing_block_rolls_back_the_new_notebook() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    let mut db = Store::open(":memory:").unwrap();
    let block = json!({"Type":"NodeParagraph","ID":BLOCK,"Properties":{"id":BLOCK}});
    db.import(1, vec![doc(DOC, "Original", json!([block])).to_string()])
        .unwrap();
    let path = root.join("duplicate.sy.zip");
    fs::write(
        &path,
        zip(&[(
            &format!("tree/{CHILD}.sy"),
            doc(CHILD, "Other", json!([block])).to_string().as_bytes(),
        )]),
    )
    .unwrap();
    let stamp = db.book_catalog().unwrap().stamp;
    assert!(db.import_sy_package(&path).is_err());
    assert_eq!(db.book_catalog().unwrap().stamp, stamp);
}

#[test]
fn adding_a_link_does_not_silently_include_a_quarantined_asset_in_a_shared_archive() {
    let dir = tempdir().unwrap();
    let data = dir.path().join("data");
    seed(&data);
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(&data).unwrap().books[0];
    let select = || {
        let item = db
            .asset_report(book)
            .unwrap()
            .files
            .into_iter()
            .find(|item| item.path == "assets/unrelated.txt")
            .unwrap();
        obobsang::assets::AssetSelection {
            id: item.id,
            token: item.token.unwrap(),
        }
    };
    db.change_assets(book, false, &[select()]).unwrap();
    let restore = select();
    let link = json!({"Type":"NodeTextMark","TextMarkType":"a",
        "TextMarkTextContent":"later link","TextMarkAHref":"assets/unrelated.txt"});
    let later = doc(
        "20261027113300-added01",
        "新引用",
        json!([{
            "Type":"NodeParagraph","ID":"20261027113300-added02","Children":[link]
        }]),
    );
    db.import(book, vec![later.to_string()]).unwrap();
    let path = dir.path().join("new.sy.zip");
    assert!(db.export_sy_package(book, None, &path).is_err());
    assert!(!path.exists());
    db.change_assets(book, true, &[restore]).unwrap();
    db.export_sy_package(book, None, &path).unwrap();
    let mut recipient = Store::open(":memory:").unwrap();
    let imported = recipient.import_sy_package(&path).unwrap().books[0];
    assert!(
        recipient
            .asset_usage(imported)
            .unwrap()
            .iter()
            .any(|item| item.path.ends_with("/unrelated.txt"))
    );
}
