use obobsang::{
    Store,
    blocks::Edit,
    cards::{
        Card,
        Direction::{self, *},
        Management::{self, *},
        Pick, QaEdit, StudyRating, Target,
    },
};
use serde_json::json;
use std::{fs, path::Path, process::Command};
use tempfile::tempdir;

fn seed(root: &Path) -> (Store, i64, Vec<Pick>) {
    let dir = root.join("data/20261027110000-box0001");
    fs::create_dir_all(dir.join(".siyuan")).unwrap();
    fs::write(
        dir.join(".siyuan/conf.json"),
        r#"{"name":"Study","closed":false}"#,
    )
    .unwrap();
    for (i, items) in [["Planet?", "Mars"], ["火星", "Phobos"]].iter().enumerate() {
        let doc = format!("2026102711010{i}-doc0001");
        let children=items.iter().enumerate().map(|(k,value)|{
            let id=format!("2026102711020{}-qa00001",i*2+k);
            json!({"Type":"NodeParagraph","ID":id,"Properties":{"id":id,"updated":&id[..14]},"Children":[{"Type":"NodeText","Data":value}]})
        }).collect::<Vec<_>>();
        let raw = json!({"Type":"NodeDocument","ID":doc,"Spec":"2","Properties":{"type":"doc","id":doc,"updated":&doc[..14],"title":format!("Study {i}")},"Children":children});
        fs::write(dir.join(format!("{doc}.sy")), raw.to_string()).unwrap();
    }
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(&root.join("data")).unwrap().books[0];
    let mut docs = db.tree(book).unwrap();
    docs.sort_by_key(|d| d.title.clone());
    let blocks = docs
        .iter()
        .flat_map(|n| db.card_blocks(book, n.id).unwrap())
        .map(|b| b.pick)
        .collect::<Vec<_>>();
    assert_eq!(blocks.len(), 4);
    (db, book, blocks)
}

fn target(c: &Card) -> Target {
    Target {
        card: c.id.clone(),
        ticket: c.ticket.clone(),
    }
}
fn get(db: &Store, book: i64, dir: &str) -> Card {
    db.cards(book)
        .unwrap()
        .cards
        .into_iter()
        .find(|c| c.direction == dir)
        .unwrap()
}
fn edit(
    db: &Store,
    book: i64,
    blocks: &[Pick],
    direction: Direction,
    card: Option<&Card>,
) -> QaEdit {
    QaEdit {
        book,
        stamp: db.cards(book).unwrap().stamp,
        blocks: blocks.to_vec(),
        direction,
        existing: card.map(target),
    }
}
fn manage(db: &Store, book: i64, dir: &str, action: Management) {
    db.manage_card(book, target(&get(db, book, dir)), action)
        .unwrap();
}
#[test]
fn creation_and_replacements_are_atomic_versioned_and_keep_schedules() {
    let root = tempdir().unwrap();
    let (db, book, mut blocks) = seed(root.path());
    let create = || edit(&db, book, &blocks[..3], Forward, None);
    let stale = create();
    let mut invalid = create();
    invalid.blocks[2] = blocks[0].clone();
    assert!(db.save_qa(invalid).is_err());
    assert!(db.cards(book).unwrap().initialize);
    let id = db.save_qa(create()).unwrap();
    assert!(db.save_qa(stale).is_err());
    assert_eq!(db.cards(book).unwrap().cards.len(), 1);
    let front = get(&db, book, "forward");
    assert_eq!(front.content, "Mars\n火星");
    let rated = db
        .study_card(StudyRating {
            book,
            card: front.id.clone(),
            revision: front.revision.clone(),
            ticket: front.ticket.clone(),
            rating: "easy".into(),
            learn_ahead: false,
            duration_ms: 100,
        })
        .unwrap();
    assert!(
        db.save_qa(edit(&db, book, &blocks, Reverse, Some(&front)))
            .is_err()
    );
    let graded = get(&db, book, "forward");
    blocks.swap(0, 1);
    assert_eq!(
        db.save_qa(edit(&db, book, &blocks, Reverse, Some(&graded)))
            .unwrap(),
        id
    );
    assert_eq!(db.cards(book).unwrap().cards.len(), 1);
    let reverse = get(&db, book, "reverse");
    assert_eq!(reverse.prompt.as_deref(), Some("Planet?\n火星\nPhobos"));
    assert_eq!(reverse.content, "Mars");
    blocks.swap(0, 1);
    db.save_qa(edit(&db, book, &blocks[..2], Bidirectional, Some(&reverse)))
        .unwrap();
    let current = get(&db, book, "forward");
    assert_eq!(current.id, front.id);
    assert_eq!(current.revision, graded.revision);
    assert_eq!(current.due, rated.due);
    assert_eq!(current.content, "Mars");
    assert_eq!(get(&db, book, "reverse").id, reverse.id);
    let snapshot = root.path().join("snapshot");
    db.export_snapshot(book, &snapshot).unwrap();
    assert!(!snapshot.join("storage/riff").exists());
}

#[test]
fn stale_document_cross_book_and_ambiguous_owners_are_rejected() {
    let root = tempdir().unwrap();
    let (mut db, book, blocks) = seed(root.path());
    let stale = edit(&db, book, &blocks, Forward, None);
    db.edit(
        blocks[2].note,
        1,
        vec![Edit::Text {
            path: vec![0, 0],
            text: "Revised".into(),
        }],
    )
    .unwrap();
    assert!(db.save_qa(stale).is_err());
    let alt = db
        .add_workspace_book(
            db.books()
                .unwrap()
                .into_iter()
                .find(|b| b.id == book)
                .unwrap()
                .workspace
                .unwrap(),
            "Other",
        )
        .unwrap();
    let data = json!({"Type":"NodeDocument","ID":"20261027120000-doc0003","Spec":"2","Properties":{"title":"duplicate"},
        "Children":[{"Type":"NodeParagraph","ID":blocks[0].block,"Children":[{"Type":"NodeText","Data":"Duplicate"}]}]});
    db.import(alt, vec![data.to_string()]).unwrap();
    assert!(db.card_blocks(alt, blocks[0].note).is_err());
    assert_eq!(db.card_blocks(book, blocks[0].note).unwrap().len(), 1);
    assert!(
        db.save_qa(edit(&db, book, &blocks[..2], Forward, None))
            .is_err()
    );
    assert!(db.cards(book).unwrap().initialize);
}

#[test]
fn manage_preserves_due_skips_deleted_direction_and_rejects_stale_tickets() {
    let root = tempdir().unwrap();
    let (db, book, blocks) = seed(root.path());
    db.save_qa(edit(&db, book, &blocks, Bidirectional, None))
        .unwrap();
    let first = get(&db, book, "forward");
    manage(&db, book, "forward", Suspend);
    assert!(get(&db, book, "forward").suspended);
    assert!(db.manage_card(book, target(&first), Remove).is_err());
    assert!(
        db.manage_card(book, target(&get(&db, book, "forward")), Suspend)
            .is_err()
    );
    manage(&db, book, "forward", Resume);
    manage(&db, book, "forward", Bury);
    assert!(!get(&db, book, "forward").eligible);
    manage(&db, book, "forward", Unbury);
    let resumed = get(&db, book, "forward");
    assert!(resumed.eligible);
    assert_eq!(first.due, resumed.due);
    manage(&db, book, "reverse", Remove);
    let remaining = get(&db, book, "forward");
    assert_eq!(remaining.removed_direction, Some(Reverse));
    assert!(
        db.save_qa(edit(
            &db,
            book,
            &blocks[..2],
            Bidirectional,
            Some(&remaining)
        ))
        .is_err()
    );
    db.save_qa(edit(&db, book, &blocks[..2], Forward, Some(&remaining)))
        .unwrap();
    manage(&db, book, "forward", Remove);
    assert!(db.cards(book).unwrap().cards.is_empty());
    assert_eq!(db.card_blocks(book, blocks[0].note).unwrap().len(), 2);
}

#[test]
#[ignore = "requires OBOBSANG_CARD_KERNEL and OBOBSANG_CARD_APP"]
fn native_history_and_management_round_trip() {
    let root = tempdir().unwrap();
    let (db, book, mut blocks) = seed(root.path());
    let sid = db
        .save_qa(edit(&db, book, &blocks[..3], Bidirectional, None))
        .unwrap();
    let front = get(&db, book, "forward");
    let back = get(&db, book, "reverse");
    blocks.swap(1, 2);
    db.save_qa(edit(&db, book, &blocks, Forward, Some(&front)))
        .unwrap();
    blocks.swap(0, 1);
    db.save_qa(edit(
        &db,
        book,
        &blocks[..2],
        Bidirectional,
        Some(&get(&db, book, "forward")),
    ))
    .unwrap();
    manage(&db, book, "forward", Bury);
    manage(&db, book, "forward", Unbury);
    manage(&db, book, "forward", Suspend);
    manage(&db, book, "reverse", Remove);
    let folder = root.path().join("native");
    let data = folder.join("workspace/data");
    fs::create_dir_all(data.parent().unwrap()).unwrap();
    db.export_current(book, &data).unwrap();
    assert!(
        Command::new("python3")
            .arg("tests/card_edit_native.py")
            .arg(&folder)
            .args([&sid, &front.id, &back.id])
            .status()
            .unwrap()
            .success()
    );
    let mut after = Store::open(":memory:").unwrap();
    let books = after.import_workspace(&data).unwrap().books;
    let b = books
        .into_iter()
        .find(|&b| after.tree(b).unwrap().iter().any(|n| n.title == "Study 0"))
        .unwrap();
    let active = get(&after, b, "forward");
    assert!(!active.suspended);
    assert!(active.held && !active.eligible);
    assert!(
        after
            .review_card(b, &active.id, &active.revision, "good", 1)
            .is_err()
    );
    assert_eq!(active.removed_direction, Some(Reverse));
    assert_eq!(active.prompt.as_deref(), Some("火星"));
    assert_eq!(active.content, "Planet?");
    assert_eq!(active.due, front.due);
    assert!(
        after.manage_card(b, target(&active), Remove).is_err(),
        "pending native session"
    );
}

#[test]
fn editing_own_learning_session_closes_it_without_losing_the_schedule() {
    let root = tempdir().unwrap();
    let (db, book, blocks) = seed(root.path());
    db.save_qa(edit(&db, book, &blocks, Forward, None)).unwrap();
    let c = get(&db, book, "forward");
    db.study_card(StudyRating {
        book,
        card: c.id,
        revision: c.revision,
        ticket: c.ticket,
        rating: "again".into(),
        learn_ahead: false,
        duration_ms: 100,
    })
    .unwrap();
    let learning = get(&db, book, "forward");
    db.save_qa(edit(&db, book, &blocks[..2], Forward, Some(&learning)))
        .unwrap();
    let updated = get(&db, book, "forward");
    assert_eq!(updated.revision, learning.revision);
    assert_eq!(updated.due, learning.due);
    assert!(!updated.early && !updated.held);
    assert_eq!(updated.content, "Mars");
    let data = root.path().join("current");
    db.export_current(book, &data).unwrap();
    let mut after = Store::open(":memory:").unwrap();
    let imported = after.import_workspace(&data).unwrap().books[0];
    assert!(!get(&after, imported, "forward").early);
}

#[test]
fn concurrent_edits_with_one_snapshot_cannot_both_commit() {
    use std::{
        sync::{Arc, Barrier},
        thread,
    };
    let tmp = tempdir().unwrap();
    let (seed_db, _, _) = seed(tmp.path());
    drop(seed_db);
    let file = tmp.path().join("test.sqlite");
    let mut db = Store::open(&file).unwrap();
    let book = db.import_workspace(&tmp.path().join("data")).unwrap().books[0];
    let doc = db.tree(book).unwrap()[0].id;
    let parts = db
        .card_blocks(book, doc)
        .unwrap()
        .into_iter()
        .map(|item| item.pick)
        .collect::<Vec<_>>();
    db.save_qa(edit(&db, book, &parts, Forward, None)).unwrap();
    let gate = Arc::new(Barrier::new(2));
    let writers = [Reverse, Bidirectional].map(|direction| {
        let path = file.clone();
        let start = gate.clone();
        let request = edit(
            &db,
            book,
            &parts,
            direction,
            Some(&get(&db, book, "forward")),
        );
        thread::spawn(move || {
            let db = Store::open(&path).unwrap();
            start.wait();
            db.save_qa(request).is_ok()
        })
    });
    let results = writers.map(|writer| writer.join().unwrap());
    assert_ne!(results[0], results[1]);
    let expected = if results[0] { Reverse } else { Bidirectional };
    let after = get(&db, book, "reverse");
    assert_eq!(after.qa_direction, Some(expected));
    assert!(after.eligible);
}

#[test]
fn converting_a_plain_card_source_is_explicit_atomic_and_reversible() {
    let tmp = tempdir().unwrap();
    let (db, book, _) = seed(tmp.path());
    let text = "正文 & 🦀\n\n保留 **原文**";
    let id = db
        .create(
            book,
            obobsang::Draft {
                title: "原文".into(),
                body: text.into(),
            },
        )
        .unwrap();
    assert!(db.card_blocks(book, id).is_err());
    assert!(db.prepare_card_source(id, 1, 1).is_err());
    assert!(db.prepare_card_source(id, 2, book).is_err());
    assert!(!db.get(id).unwrap().structured);
    assert!(db.history(id).unwrap().is_empty());
    let next = db.prepare_card_source(id, 1, book).unwrap();
    assert_eq!(next, 2);
    assert_eq!(db.prepare_card_source(id, 2, book).unwrap(), 2);
    let blocks = db.card_blocks(book, id).unwrap();
    assert_eq!(blocks.len(), 2);
    assert_eq!(db.get(id).unwrap().body, text);
    assert_eq!(db.history(id).unwrap().len(), 1);
    assert!(!db.get(id).unwrap().trash);
    db.restore(id, 2, 1).unwrap();
    assert!(!db.get(id).unwrap().structured);
    assert_eq!(db.get(id).unwrap().body, text);
    let blank = db
        .create(
            book,
            obobsang::Draft {
                title: "空".into(),
                body: " ".into(),
            },
        )
        .unwrap();
    assert!(db.prepare_card_source(blank, 1, book).is_err());
    assert!(!db.get(blank).unwrap().structured);
}
