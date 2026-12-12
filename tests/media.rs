use obobsang::{Draft, Store, book_state::Change};
use serde_json::{Value, json};
use std::{fs, path::Path};
use tempfile::tempdir;

const BOX: &str = "20261027110000-box0001";
fn wave(seed: u8) -> Vec<u8> {
    let mut data = b"RIFF".to_vec();
    data.extend(8036_u32.to_le_bytes());
    data.extend(b"WAVEfmt ");
    data.extend(16_u32.to_le_bytes());
    data.extend(1_u16.to_le_bytes());
    data.extend(1_u16.to_le_bytes());
    data.extend(8000_u32.to_le_bytes());
    data.extend(8000_u32.to_le_bytes());
    data.extend(1_u16.to_le_bytes());
    data.extend(8_u16.to_le_bytes());
    data.extend(b"data");
    data.extend(8000_u32.to_le_bytes());
    data.extend((0..8000).map(|i| seed + (i % 20) as u8));
    data
}
fn write(root: &Path, name: &str, data: impl AsRef<[u8]>) {
    let path = root.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, data).unwrap();
}
fn text(link: &str) -> Value {
    json!({"Type":"NodeTextMark","TextMarkType":"a","TextMarkAHref":link,"TextMarkTextContent":"位置"})
}
fn fixture(root: &Path, mut children: Vec<Value>) -> (Store, i64, i64) {
    for (i, node) in children.iter_mut().enumerate() {
        node["ID"] = json!(format!("block{i}"));
    }
    let mut db = Store::open(":memory:").unwrap();
    write(
        root,
        &format!("{BOX}/.siyuan/conf.json"),
        r#"{"name":"测试"}"#,
    );
    write(root,&format!("{BOX}/doc.sy"),json!({"Type":"NodeDocument","Spec":"2","ID":"doc","Properties":{"title":"媒体"},"Children":children}).to_string());
    let book = db.import_workspace(root).unwrap().books[0];
    let id = db.tree(book).unwrap()[0].id;
    (db, book, id)
}

#[test]
fn scope_fragments_stale_attributes_and_privacy() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    let plain = wave(1);
    let own = wave(2);
    let book = wave(3);
    write(root, "assets/a #b.wav", &plain);
    write(root, &format!("{BOX}/assets/a #b.wav"), &book);
    write(root, &format!("{BOX}/doc/assets/a #b.wav"), &own);
    let markup = [
        r#"<audio data-src="assets/no.wav" src="assets/a%20%23b.wav#t=0.1" controls></audio>"#,
        r#"<AUDIO SRC=" &#32;" DATA-SRC='assets/a%20%23b.wav#t=npt:00:00:00.125,00:00:00.75'></AUDIO>"#,
        r#"<audio><source src="assets/a%20%23b.wav" type="audio/wav"></audio>"#,
        r#"<audio src="https://example.org/media" data-src="assets/a%20%23b.wav"></audio>"#,
        r#"<audio src="assets/a%20%23b.wav" src="assets/b.wav"></audio>"#,
        r#"<audio><source src="assets/a%20%23b.wav"><source src="assets/other.wav"></audio>"#,
    ];
    let mut blocks: Vec<_> = markup
        .iter()
        .map(|value| json!({"Type":"NodeAudio","Data":value}))
        .collect();
    blocks.push(json!({"Type":"NodeParagraph","Children":[text(&format!("assets/a%20%23b.wav?box={BOX}#t=0.2")),text("assets/a%20%23b.wav?box=20261111121212-box0002#t=0.2")]}));
    let (db, _, id) = fixture(root, blocks);
    for i in 0..3 {
        let info = db.media_info(id, 1, &[i]).unwrap();
        assert_eq!(info.name, "a #b.wav");
        assert_eq!(db.media_bytes(id, 1, &[i], &info.token).unwrap(), own);
        assert_eq!(info.start_ms, [Some(100), Some(125), None][i]);
        if i == 1 {
            assert_eq!(info.end_ms, Some(750))
        }
        assert!(db.media_bytes(id, 1, &[(i + 1) % 3], &info.token).is_err());
    }
    for i in 3..6 {
        assert!(db.media_info(id, 1, &[i]).is_err())
    }
    let item = db.media_info(id, 1, &[6, 0]).unwrap();
    assert_eq!(item.start_ms, Some(200));
    assert_eq!(db.media_bytes(id, 1, &[6, 0], &item.token).unwrap(), book);
    assert!(db.media_info(id, 1, &[6, 1]).is_err());
    let item = db.media_info(id, 1, &[1]).unwrap();
    for ms in [124, 750, u64::MAX] {
        assert!(db.media_mark(id, 1, &[1], &item.token, ms, "").is_err())
    }
    let rev = db
        .media_mark(id, 1, &[1], &item.token, 500, "标注 A < B & C")
        .unwrap();
    let root = db.document(id, rev).unwrap();
    let new = &root["Children"][7]["Children"][0];
    assert_eq!(new["TextMarkAHref"], "assets/a%20%23b.wav#t=0.500,0.750");
    assert_eq!(
        db.display_document(id, rev).unwrap()["Children"][7]["Children"][0]["TextMarkTextContent"],
        "▶ 00:00:00.500 标注 A < B & C"
    );
    assert_eq!(db.media_info(id, rev, &[7, 0]).unwrap().asset, item.asset);
    assert_eq!(db.history(id).unwrap().len(), 1);
    assert_eq!(db.restore(id, rev, 1).unwrap(), 3);
    assert_eq!(
        db.document(id, 3).unwrap()["Children"]
            .as_array()
            .unwrap()
            .len(),
        7
    );
}
#[test]
fn rejects_bad_schemes_paths_fragments_and_fake_media() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    write(root, "assets/a.wav", wave(5));
    write(root, "assets/a b.wav", wave(6));
    write(root, "assets/a%20b.wav", wave(7));
    write(
        root,
        "assets/bad.mp3",
        b"#EXTM3U\nhttps://example.invalid/list",
    );
    let denied = [
        "file:///tmp/a.wav",
        "javascript:a.wav",
        "//example.invalid/a.wav",
        "assets/%2e%2e/a.wav",
        "assets/a%20b.wav",
        "assets/%2fa.wav",
        "assets/../a.wav",
        "assets/./a.wav",
        "assets/a.wav?url=https://example.invalid",
        "assets/a.wav#t=-1",
        "assets/a.wav#t=NaN",
        "assets/a.wav#t=1,1",
        "assets/a.wav#t=00:99:99",
        "assets/a.wav#t=0.0001",
        "assets/a.wav#t=360001",
        "assets/a.wav#t=12#t=1",
    ];
    let mut children: Vec<_> = denied.iter().map(|href| text(href)).collect();
    children.push(text("assets/bad.mp3"));
    children.push(json!({"Type":"NodeLink","Children":[{"Type":"NodeLinkDest","Data":"assets/a.wav#t=,0.75"}]}));
    children.push(text("assets/a b.wav"));
    let (db, _, id) = fixture(
        root,
        vec![json!({"Type":"NodeParagraph","Children":children})],
    );
    for (i, href) in denied.iter().enumerate() {
        assert!(db.media_info(id, 1, &[0, i]).is_err(), "{href}")
    }
    let path = [0, denied.len()];
    let info = db.media_info(id, 1, &path).unwrap();
    assert!(db.media_bytes(id, 1, &path, &info.token).is_err());
    assert!(db.media_mark(id, 1, &path, &info.token, 400, "").is_err());
    let duplicate = [0, denied.len() + 2];
    let info = db.media_info(id, 1, &duplicate).unwrap();
    assert!(
        db.media_mark(id, 1, &duplicate, &info.token, 500, "")
            .is_err()
    );
    let info = db.media_info(id, 1, &[0, denied.len() + 1]).unwrap();
    assert_eq!((info.start_ms, info.end_ms), (Some(0), Some(750)));
    assert!(db.media_info(id, 1, &[usize::MAX]).is_err());
    assert!(db.media_info(id, 1, &[]).is_err());
}
#[test]
fn local_attachments_stale_revisions_closed_books_and_readonly_snapshots() {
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
    db.attach(id, 1, "a.wav", &wave(8)).unwrap();
    let key = db.media_info(id, 2, &[1]).unwrap();
    assert!(key.asset < 0);
    assert_eq!(db.media_bytes(id, 2, &[1], &key.token).unwrap(), wave(8));
    assert!(db.media_mark(id, 2, &[1], &key.token, 0, "a\nb").is_err());
    db.add_book("second").unwrap();
    db.change_book(1, &db.book_catalog().unwrap().stamp, Change::Close)
        .unwrap();
    assert!(db.media_bytes(id, 2, &[1], &key.token).is_err());
    db.change_book(1, &db.book_catalog().unwrap().stamp, Change::Open)
        .unwrap();
    assert!(db.media_bytes(id, 2, &[1], &key.token).is_err());
    let key = db.media_info(id, 2, &[1]).unwrap();
    assert_eq!(
        db.media_mark(id, 2, &[1], &key.token, 125, "note").unwrap(),
        3
    );
    assert!(
        db.media_mark(id, 2, &[1], &key.token, 300, "duplicate")
            .is_err()
    );
    assert_eq!(db.history(id).unwrap().len(), 2);
    let out = tempdir().unwrap();
    let folder = out.path().join("current");
    db.export_current(1, &folder).unwrap();
    let mut other = Store::open(":memory:").unwrap();
    let book = other.import_workspace(&folder).unwrap().books[0];
    let restored = other.tree(book).unwrap()[0].id;
    let item = other.media_info(restored, 1, &[2, 0]).unwrap();
    assert_eq!(item.start_ms, Some(125));
    assert_eq!(
        other
            .media_bytes(restored, 1, &[2, 0], &item.token)
            .unwrap(),
        wave(8)
    );
    db.trash(id, 3, true).unwrap();
    assert!(db.media_info(id, 4, &[1]).is_err());
}
