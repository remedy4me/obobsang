use obobsang::{Draft, Store, blocks::Edit};
use serde_json::json;

fn image(db: &Store, book: i64, body: &str, ocr: &str) -> (i64, i64, String) {
    let id = db
        .create(
            book,
            Draft {
                title: "笔记".into(),
                body: body.into(),
            },
        )
        .unwrap();
    let rev = db.attach(id, 1, "图注-Alt.png", b"png").unwrap();
    let asset = db.assets(id).unwrap()[0].id;
    let info = db.ocr_get(id, asset).unwrap();
    db.ocr_save(id, asset, &info.version, ocr).unwrap();
    let root = db.document(id, rev).unwrap();
    let block = root["Children"].as_array().unwrap().last().unwrap()["ID"]
        .as_str()
        .unwrap()
        .to_owned();
    (id, asset, block)
}

#[test]
fn image_hits_use_visible_block_and_bounded_unicode_snippets() {
    let db = Store::open(":memory:").unwrap();
    let source = format!("{}报表⭐ \"Budget\" {}", "前".repeat(80), "后".repeat(200));
    let (id, _, block) = image(&db, 1, "正文", &source);
    for (term, expected) in [
        ("报", "报"),
        ("表⭐", "表⭐"),
        ("报表⭐", "报表⭐"),
        ("\"BUDGET\"", "\"Budget\""),
    ] {
        for kind in ["", "NodeImage"] {
            let results = db.search(Some(1), term, kind, "", None).unwrap();
            assert_eq!(results.hits.len(), 1);
            let hit = &results.hits[0];
            assert_eq!(hit.kind, "NodeImage");
            assert_eq!(hit.block, block);
            assert_eq!(hit.id, id);
            assert_eq!(hit.matched, expected);
            assert!(hit.before.starts_with('…') && hit.before.chars().count() == 49);
            assert!(hit.after.ends_with('…') && hit.after.chars().count() == 81);
            assert!(hit.previous.is_empty() && hit.following.is_empty());
        }
        assert!(
            db.search(None, term, "NodeParagraph", "", None)
                .unwrap()
                .hits
                .is_empty()
        );
    }
    let all = db.search(None, "", "NodeImage", "", None).unwrap();
    assert_eq!(all.hits.len(), 1);
    assert_eq!(all.hits[0].after, format!("{}…", "前".repeat(80)));
    let alt = db.search(None, "alt", "", "", None).unwrap();
    assert_eq!(alt.hits.len(), 1);
    assert_eq!(alt.hits[0].kind, "NodeParagraph");
    assert_eq!(alt.hits[0].before, "图注-");
    assert_eq!(alt.hits[0].after, ".png");
    assert!(
        db.search(None, "alt", "NodeImage", "", None)
            .unwrap()
            .hits
            .is_empty()
    );
    assert!(
        db.search(None, "span", "", "", None)
            .unwrap()
            .hits
            .is_empty()
    );
}

#[test]
fn tags_are_bound_to_the_image_owner_not_the_whole_note() {
    let db = Store::open(":memory:").unwrap();
    let (id, _, _) = image(&db, 1, "正文", "可识别文字");
    db.edit(
        id,
        2,
        vec![
            Edit::Tag {
                index: 0,
                label: "别处".into(),
            },
            Edit::Tag {
                index: 1,
                label: "Project/子类".into(),
            },
        ],
    )
    .unwrap();
    for kind in ["", "NodeImage"] {
        for term in ["可识别", "字"] {
            let hits = db.search(None, term, kind, "#PROJECT#", None).unwrap().hits;
            assert_eq!(hits.len(), 1);
            assert_eq!(hits[0].kind, "NodeImage");
            assert!(
                db.search(None, term, kind, "别处", None)
                    .unwrap()
                    .hits
                    .is_empty()
            );
        }
    }
}

#[test]
fn scoped_image_search_tracks_updates_trash_restores_and_detached_references() {
    let db = Store::open(":memory:").unwrap();
    let other = db.add_book("另一册").unwrap();
    let (a, asset, _) = image(&db, 1, "正文", "识别文字");
    let (b, _, _) = image(&db, other, "正文", "识别文字");
    let ids = |book, term| {
        db.search(book, term, "", "", None)
            .unwrap()
            .hits
            .into_iter()
            .map(|hit| hit.id)
            .collect::<Vec<_>>()
    };
    assert_eq!(ids(None, "识别文字"), [b, a]);
    assert_eq!(ids(Some(1), "识别"), [a]);
    assert_eq!(ids(Some(other), "识别文字"), [b]);
    let old = db.ocr_get(a, asset).unwrap();
    db.ocr_save(a, asset, &old.version, "新内容").unwrap();
    assert_eq!(ids(None, "识别文字"), [b]);
    assert_eq!(ids(None, "新内容"), [a]);
    db.trash(b, 2, true).unwrap();
    assert!(ids(None, "识别").is_empty());
    db.trash(b, 3, false).unwrap();
    assert_eq!(ids(None, "识别"), [b]);
    let rev = db.edit(a, 2, vec![Edit::Delete { index: 1 }]).unwrap();
    assert!(ids(None, "新内容").is_empty());
    db.restore(a, rev, 2).unwrap();
    assert_eq!(ids(None, "新内容"), [a]);
}

#[test]
fn cursor_can_resume_at_an_image_after_fifty_paragraphs() {
    let db = Store::open(":memory:").unwrap();
    let (id, _, block) = image(&db, 1, &vec!["Search"; 50].join("\n\n"), "Search OCR");
    let page = db.search(None, "search", "", "", None).unwrap();
    assert_eq!(page.hits.len(), 50);
    assert!(page.hits.iter().all(|hit| hit.kind == "NodeParagraph"));
    let cursor = page.next.unwrap();
    assert_eq!(cursor.note, id);
    let rest = db.search(None, "search", "", "", Some(cursor)).unwrap();
    assert_eq!(rest.hits.len(), 1);
    assert_eq!(rest.hits[0].block, block);
    assert_eq!(rest.hits[0].kind, "NodeImage");
    assert!(rest.next.is_none());
}

#[test]
fn structural_table_names_never_appear_as_text() {
    let mut db = Store::open(":memory:").unwrap();
    let doc = json!({"Type":"NodeDocument","ID":"root","Spec":"2","Properties":{"title":"table thead tr th"},
    "Children":[{"Type":"NodeTable","ID":"table","Data":"table","Children":[
        {"Type":"NodeTableHead","Data":"thead","Children":[
            {"Type":"NodeTableRow","Data":"tr","Children":[
                {"Type":"NodeTableCell","Data":"th","Children":[{"Type":"NodeText","Data":"标题"}]}
            ]}
        ]}
    ]}]});
    db.import(1, vec![doc.to_string()]).unwrap();
    for word in ["table", "thead", "tr", "th"] {
        assert!(
            db.search(None, word, "NodeTable", "", None)
                .unwrap()
                .hits
                .is_empty()
        );
    }
    let found = db.search(None, "标题", "NodeTable", "", None).unwrap();
    assert_eq!(found.hits[0].before, "");
    assert_eq!(found.hits[0].after, "\t\n");
}

#[test]
fn old_read_only_profile_does_not_require_ocr_tables() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("legacy.db");
    {
        let db = rusqlite::Connection::open(&path).unwrap();
        db.execute_batch(concat!(
            include_str!("../src/schema.sql"),
            include_str!("../src/links.sql"),
            include_str!("../src/workspace.sql"),
            include_str!("../src/blocks.sql"),
            "ALTER TABLE resources ADD COLUMN edited BLOB;
            ALTER TABLE resources ADD COLUMN revision INTEGER NOT NULL DEFAULT 1;
            CREATE TABLE attachments(id INTEGER PRIMARY KEY,note INTEGER NOT NULL REFERENCES notes(id),
                path TEXT NOT NULL UNIQUE,data BLOB NOT NULL);
            INSERT INTO notes(book,title,body) VALUES(1,'旧库','原本的内容');
            PRAGMA user_version=6;"
        )).unwrap();
    }
    let db = Store::read_only(&path).unwrap();
    assert_eq!(
        db.search(None, "原本的内容", "", "", None)
            .unwrap()
            .hits
            .len(),
        1
    );
    assert!(
        db.search(None, "", "NodeImage", "", None)
            .unwrap()
            .hits
            .is_empty()
    );
}

#[test]
fn read_only_search_cannot_use_a_pending_image_mapping() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("current.db");
    let db = Store::open(&path).unwrap();
    let (id, _, _) = image(&db, 1, "正文", "旧照片上的字");
    let reader = Store::read_only(&path).unwrap();
    let count = || {
        reader
            .search(None, "旧照片", "NodeImage", "", None)
            .unwrap()
            .hits
            .len()
    };
    assert_eq!(count(), 1);
    db.edit(id, 2, vec![Edit::Delete { index: 1 }]).unwrap();
    assert_eq!(count(), 0);
}

#[test]
fn cursor_in_one_image_heavy_note_has_no_duplicates() {
    let db = Store::open(":memory:").unwrap();
    let (id, _, block) = image(&db, 1, "正文", "匹配图片 0");
    let mut rev = 2;
    for i in 1..53 {
        rev = db.attach(id, rev, "图.png", b"png").unwrap();
        let asset = db
            .assets(id)
            .unwrap()
            .into_iter()
            .map(|a| a.id)
            .min()
            .unwrap();
        let info = db.ocr_get(id, asset).unwrap();
        db.ocr_save(id, asset, &info.version, &format!("匹配图片 {i}"))
            .unwrap();
    }
    let first = db.search(None, "匹配图片", "NodeImage", "", None).unwrap();
    assert_eq!(first.hits.len(), 50);
    assert!(first.next.is_some());
    let last = db
        .search(None, "匹配图片", "NodeImage", "", first.next)
        .unwrap();
    assert!(last.next.is_none());
    assert_eq!(last.hits.len(), 3);
    let blocks = first
        .hits
        .into_iter()
        .chain(last.hits)
        .map(|hit| hit.block)
        .collect::<std::collections::HashSet<_>>();
    assert_eq!(blocks.len(), 53);
    assert!(blocks.contains(&block));
}
