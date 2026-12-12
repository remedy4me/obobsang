use obobsang::{
    Store,
    blocks::Edit,
    book_state::Change,
    cards::{Direction, QaEdit, RoundAction, RoundScope, RoundView},
};
use serde_json::json;
use std::{fs, path::Path, process::Command};
use tempfile::tempdir;

fn setup(root: &Path) -> (Store, i64, i64) {
    let data = root.join("data");
    for i in 0..2 {
        let dir = data.join(format!("20261027110000-box000{i}"));
        fs::create_dir_all(dir.join(".siyuan")).unwrap();
        fs::write(
            dir.join(".siyuan/conf.json"),
            json!({"name":format!("Study {i}"),"closed":false}).to_string(),
        )
        .unwrap();
        let doc = format!("20261027110100-doc000{i}");
        let children:Vec<_>=["Red planet?", "火星"].iter().enumerate().map(|(n,text)|{
            let id=format!("2026102711020{i}-blk000{n}");
            json!({"ID":id,"Type":"NodeParagraph","Properties":{"id":id,"updated":&id[..14]},"Children":[{"Type":"NodeText","Data":text}]})
        }).collect();
        fs::write(dir.join(format!("{doc}.sy")),json!({"ID":doc,"Type":"NodeDocument","Spec":"2","Properties":{"id":doc,"title":format!("Planets {i}"),"type":"doc","updated":&doc[..14]},"Children":children}).to_string()).unwrap();
    }
    let mut db = Store::open(root.join("local.sqlite")).unwrap();
    let books = db.import_workspace(&data).unwrap().books;
    let (a, b) = (books[0], books[1]);
    for book in [a, b] {
        let note = db.tree(book).unwrap()[0].id;
        let blocks = db.card_blocks(book, note).unwrap();
        if book == a {
            db.save_qa(QaEdit {
                book,
                stamp: db.cards(book).unwrap().stamp,
                existing: None,
                direction: Direction::Bidirectional,
                blocks: blocks.into_iter().map(|c| c.pick).collect(),
            })
            .unwrap();
        } else {
            db.create_card(note, 1, &blocks[0].pick.block).unwrap();
        }
    }
    (db, a, b)
}
fn scope(books: &[i64]) -> RoundScope {
    RoundScope {
        books: books.to_vec(),
        sets: vec![],
        limit: 20,
    }
}
fn start(db: &Store, a: i64, books: &[i64]) -> String {
    let s = scope(books);
    db.start_round(a, &s, &db.round_plan(a, &s).unwrap().token)
        .unwrap()
}
fn rate(v: &RoundView, rating: &str) -> RoundAction {
    let c = v.next.as_ref().unwrap();
    RoundAction::Rate {
        card: c.id.clone(),
        rating: rating.into(),
        duration_ms: 310,
        learn_ahead: c.early,
    }
}
#[test]
fn shared_queue_survives_restart_and_guards_stale_actions() {
    let tmp = tempdir().unwrap();
    let (db, a, b) = setup(tmp.path());
    let s = scope(&[a, b]);
    let plan = db.round_plan(a, &s).unwrap();
    assert_eq!((plan.count, plan.new), (3, 3));
    let sid = db.start_round(a, &s, &plan.token).unwrap();
    assert!(db.start_round(a, &s, &plan.token).is_err());
    assert!(db.due_cards(a).unwrap().is_empty() && db.due_cards(b).unwrap().is_empty());
    let c = db.cards(b).unwrap().cards.pop().unwrap();
    assert!(c.held && db.review_card(b, &c.id, &c.revision, "easy", 10).is_err());
    let v = db.study_round(a, &sid).unwrap();
    assert_eq!(v.total, 3);
    assert!(
        db.round_action(a, &sid, &v.token, RoundAction::Finish)
            .is_err()
    );
    assert!(db.round_action(a, &sid, &v.token, rate(&v, "bad")).is_err());
    let peer = Store::open(tmp.path().join("local.sqlite")).unwrap();
    db.round_action(a, &sid, &v.token, rate(&v, "easy"))
        .unwrap();
    assert!(
        peer.round_action(a, &sid, &v.token, rate(&v, "easy"))
            .is_err()
    );
    let v = db.study_round(a, &sid).unwrap();
    assert_eq!(
        (v.finished, v.scores, v.duration_ms),
        (1, [0, 0, 0, 1], 310)
    );
    assert!(v.undo);
    assert!(!peer.study_round(a, &sid).unwrap().undo);
    drop(db);
    let plan = peer.round_plan(b, &scope(&[b])).unwrap();
    assert_eq!(plan.active[0].id, sid);
    let v = peer.study_round(b, &sid).unwrap();
    assert!(!v.undo);
    peer.round_action(b, &sid, &v.token, rate(&v, "easy"))
        .unwrap();
    let v = peer.study_round(b, &sid).unwrap();
    assert_eq!(
        (v.finished, v.siblings, v.skipped, v.duration_ms),
        (2, 1, 1, 620)
    );
    assert!(v.next.is_none());
    peer.round_action(b, &sid, &v.token, RoundAction::Finish)
        .unwrap();
    assert!(peer.study_round(a, &sid).is_err());
    assert!(peer.cards(a).unwrap().cards.iter().all(|c| !c.held));
}
#[test]
fn siblings_undo_and_learn_ahead() {
    let tmp = tempdir().unwrap();
    let (db, a, _) = setup(tmp.path());
    let sid = start(&db, a, &[a]);
    let before = db.study_round(a, &sid).unwrap();
    db.round_action(a, &sid, &before.token, rate(&before, "again"))
        .unwrap();
    let v = db.study_round(a, &sid).unwrap();
    assert_eq!((v.siblings, v.skipped), (1, 1));
    assert!(v.undo);
    db.round_action(a, &sid, &v.token, RoundAction::Undo)
        .unwrap();
    let v = db.study_round(a, &sid).unwrap();
    assert!(!v.undo);
    assert_eq!(
        (v.siblings, v.skipped, v.scores, v.duration_ms),
        (0, 0, [0; 4], 0)
    );
    assert_eq!(v.next.as_ref().unwrap().id, before.next.unwrap().id);
    assert!(
        db.cards(a)
            .unwrap()
            .cards
            .iter()
            .all(|c| !c.sibling_buried && c.state == "new")
    );
    db.round_action(a, &sid, &v.token, rate(&v, "again"))
        .unwrap();
    let v = db.study_round(a, &sid).unwrap();
    if let Some(c) = &v.next {
        assert!(c.early);
        let mut action = rate(&v, "easy");
        if let RoundAction::Rate { learn_ahead, .. } = &mut action {
            *learn_ahead = false;
        }
        assert!(db.round_action(a, &sid, &v.token, action).is_err());
        db.round_action(a, &sid, &v.token, rate(&v, "easy"))
            .unwrap();
        let v = db.study_round(a, &sid).unwrap();
        assert_eq!(v.scores, [1, 0, 0, 1]);
        db.round_action(a, &sid, &v.token, RoundAction::Undo)
            .unwrap();
        assert!(db.study_round(a, &sid).unwrap().next.unwrap().early);
    }
}
#[test]
fn closed_notebook_source_change_and_scope_guards() {
    let tmp = tempdir().unwrap();
    let (db, a, b) = setup(tmp.path());
    for books in [vec![], vec![a, a], vec![1], vec![a, 7777]] {
        assert!(db.round_plan(a, &scope(&books)).is_err());
    }
    let mut s = scope(&[a, b]);
    s.limit = 1;
    assert_eq!(db.round_plan(a, &s).unwrap().count, 1);
    s.sets = vec!["unknown".into()];
    assert!(db.round_plan(a, &s).is_err());
    let sid = start(&db, a, &[a, b]);
    let v = db.study_round(a, &sid).unwrap();
    let note = db.tree(b).unwrap()[0].id;
    db.edit(
        note,
        1,
        vec![Edit::Text {
            path: vec![0, 0],
            text: "Updated".into(),
        }],
    )
    .unwrap();
    assert!(
        db.round_action(a, &sid, &v.token, rate(&v, "again"))
            .is_err()
    );
    db.change_book(b, &db.book_catalog().unwrap().stamp, Change::Close)
        .unwrap();
    let v = db.study_round(a, &sid).unwrap();
    assert!(v.blocked > 0 && v.next.is_none());
    assert!(db.study_round(b, &sid).is_err());
    db.change_book(b, &db.book_catalog().unwrap().stamp, Change::Open)
        .unwrap();
    let v = db.study_round(a, &sid).unwrap();
    db.round_action(
        a,
        &sid,
        &v.token,
        RoundAction::Skip {
            card: v.next.as_ref().unwrap().id.clone(),
        },
    )
    .unwrap();
    let v = db.study_round(a, &sid).unwrap();
    assert_eq!(v.skipped, 1);
    db.round_action(a, &sid, &v.token, RoundAction::Abandon)
        .unwrap();
    assert_eq!(db.round_plan(a, &scope(&[a, b])).unwrap().count, 3);
}
fn kernel(path: &Path, args: &[&str]) {
    let status = Command::new("python3")
        .args(["-B", "tests/card_round_native.py"])
        .arg(path)
        .args(args)
        .status()
        .unwrap();
    assert!(status.success());
}
#[test]
#[ignore = "requires SiYuan kernel and app, run away from midnight"]
fn native_set_round_undo_and_resume() {
    let tmp = tempdir().unwrap();
    let (db, a, b) = setup(tmp.path());
    let seed = tmp.path().join("seed");
    let set = db.cards(a).unwrap().sets.remove(0).id;
    let quick = db.cards(b).unwrap().cards.remove(0).id;
    let qa = db.cards(a).unwrap().cards;
    let export = |db: &Store, book: i64, folder: &Path| {
        fs::create_dir_all(folder.join("workspace")).unwrap();
        db.export_current(book, &folder.join("workspace/data"))
            .unwrap();
    };
    export(&db, a, &seed);
    kernel(&seed, &["seed", &set, &qa[0].id, &qa[1].id]);
    let load = |folder: &Path| {
        let mut db = Store::open(":memory:").unwrap();
        let books = db
            .import_workspace(&folder.join("workspace/data"))
            .unwrap()
            .books;
        let relevant: Vec<_> = books
            .into_iter()
            .filter(|&b| {
                db.tree(b)
                    .unwrap()
                    .iter()
                    .any(|n| n.title.starts_with("Planets"))
            })
            .collect();
        assert_eq!(relevant.len(), 2);
        (db, relevant)
    };
    let (db, books) = load(&seed);
    let a = books[0];
    let mut s = scope(&books);
    s.sets = vec![set];
    let plan = db.round_plan(a, &s).unwrap();
    assert_eq!(plan.count, 2);
    let sid = db.start_round(a, &s, &plan.token).unwrap();
    let v = db.study_round(a, &sid).unwrap();
    assert_ne!(v.next.as_ref().unwrap().id, quick);
    db.round_action(a, &sid, &v.token, rate(&v, "again"))
        .unwrap();
    let v = db.study_round(a, &sid).unwrap();
    assert_eq!(v.siblings, 1);
    db.round_action(a, &sid, &v.token, RoundAction::Undo)
        .unwrap();
    let v = db.study_round(a, &sid).unwrap();
    db.round_action(a, &sid, &v.token, rate(&v, "again"))
        .unwrap();
    let mid = tmp.path().join("mid");
    export(&db, a, &mid);
    kernel(&mid, &["resume", &sid]);
    let (db, books) = load(&mid);
    let a = books[0];
    let v = db.study_round(a, &sid).unwrap();
    assert_eq!((v.scores, v.finished, v.siblings), ([1, 0, 0, 1], 1, 1));
    db.round_action(a, &sid, &v.token, RoundAction::Finish)
        .unwrap();
    let end = tmp.path().join("end");
    export(&db, a, &end);
    kernel(&end, &["completed", &sid]);
}

#[test]
fn limited_selection_never_locks_siblings_against_one_another() {
    let tmp = tempdir().unwrap();
    let (db, a, b) = setup(tmp.path());
    let mut s = scope(&[a]);
    s.limit = 1;
    let sid = db
        .start_round(a, &s, &db.round_plan(a, &s).unwrap().token)
        .unwrap();
    assert_eq!(db.round_plan(a, &scope(&[a])).unwrap().count, 0);
    assert_eq!(db.round_plan(a, &scope(&[a, b])).unwrap().count, 1);
    let v = db.study_round(a, &sid).unwrap();
    db.round_action(a, &sid, &v.token, rate(&v, "easy"))
        .unwrap();
    assert!(db.cards(a).unwrap().cards.iter().any(|c| c.sibling_buried));
    let v = db.study_round(a, &sid).unwrap();
    assert!(v.undo);
    db.round_action(a, &sid, &v.token, RoundAction::Undo)
        .unwrap();
    assert!(db.cards(a).unwrap().cards.iter().all(|c| !c.sibling_buried));
}
