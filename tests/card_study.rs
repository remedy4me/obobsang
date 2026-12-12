use obobsang::{
    Draft, Store,
    blocks::Edit,
    cards::{Card, StudyRating},
};
use serde_json::Value;
use std::{fs, path::Path, process::Command};
use tempfile::tempdir;

fn rate(book: i64, c: &Card, rating: &str, learn_ahead: bool) -> StudyRating {
    StudyRating {
        book,
        card: c.id.clone(),
        revision: c.revision.clone(),
        ticket: c.ticket.clone(),
        rating: rating.into(),
        duration_ms: 120,
        learn_ahead,
    }
}
fn quick(path: &Path) -> (Store, i64, Card) {
    let db = Store::open(":memory:").unwrap();
    db.create(
        1,
        Draft {
            title: "Planets".into(),
            body: "Mars".into(),
        },
    )
    .unwrap();
    db.export_current(1, path).unwrap();
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(path).unwrap().books[0];
    let id = db.tree(book).unwrap()[0].id;
    let doc = db.document(id, 1).unwrap();
    db.create_card(id, 1, doc["Children"][0]["ID"].as_str().unwrap())
        .unwrap();
    let card = db.due_cards(book).unwrap().remove(0);
    (db, book, card)
}
#[test]
fn ticket_guards_answer_and_schedule_and_denies_early_new_or_graduated() {
    let tmp = tempdir().unwrap();
    let (db, book, c) = quick(&tmp.path().join("data"));
    assert!(db.study_card(rate(book, &c, "good", true)).is_err());
    assert!(db.study_card(rate(book, &c, "wrong", false)).is_err());
    db.edit(
        c.note,
        1,
        vec![Edit::Text {
            path: vec![0, 0],
            text: "Changed".into(),
        }],
    )
    .unwrap();
    let fresh = db.due_cards(book).unwrap().remove(0);
    assert_eq!(fresh.revision, c.revision);
    assert_ne!(fresh.ticket, c.ticket);
    assert!(db.study_card(rate(book, &c, "again", false)).is_err());
    db.study_card(rate(book, &fresh, "easy", false)).unwrap();
    assert!(db.study_card(rate(book, &fresh, "easy", false)).is_err());
    let next = db.cards(book).unwrap().cards.remove(0);
    assert_eq!(next.state, "review");
    assert!(!next.early && !next.eligible);
    assert!(db.study_card(rate(book, &next, "good", true)).is_err());
}

#[test]
fn learn_ahead_requires_a_matched_session_and_survives_reimport() {
    let tmp = tempdir().unwrap();
    let (db, book, c) = quick(&tmp.path().join("data"));
    db.review_card(book, &c.id, &c.revision, "again", 100)
        .unwrap();
    let no_session = db.cards(book).unwrap().cards.remove(0);
    assert!(!no_session.early);
    assert!(
        db.study_card(rate(book, &no_session, "good", true))
            .is_err()
    );
    let (db, book, c) = quick(&tmp.path().join("other"));
    db.study_card(rate(book, &c, "again", false)).unwrap();
    let path = tmp.path().join("export");
    db.export_current(book, &path).unwrap();
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(&path).unwrap().books[0];
    let early = db.cards(book).unwrap().cards.remove(0);
    assert!(!early.eligible);
    assert!(db.study_card(rate(book, &early, "good", false)).is_err());
    // An interval that crosses midnight is not eligible for early learning.
    if chrono::DateTime::from_timestamp_millis(early.due)
        .unwrap()
        .with_timezone(&chrono::Local)
        .date_naive()
        != chrono::Local::now().date_naive()
    {
        assert!(!early.early);
        return;
    }
    assert!(early.early);
    db.study_card(rate(book, &early, "good", true)).unwrap();
    assert!(!db.cards(book).unwrap().cards[0].early);
    assert!(db.study_card(rate(book, &early, "good", true)).is_err());
}

fn native(path: &Path, mode: &str, args: &[&str]) {
    let status = Command::new("python3")
        .arg("tests/card_study_native.py")
        .arg(path)
        .arg(mode)
        .args(args)
        .status()
        .unwrap();
    assert!(status.success(), "{mode} failed");
}
#[test]
#[ignore = "requires OBOBSANG_CARD_KERNEL and OBOBSANG_CARD_APP, run away from local midnight"]
fn original_qa_buries_sibling_and_kernel_can_resume_same_session() {
    let tmp = tempdir().unwrap();
    let seed = tmp.path().join("seed");
    let resume = tmp.path().join("resume");
    let finished = tmp.path().join("finished");
    native(&seed, "seed", &[]);
    let mut db = Store::open(":memory:").unwrap();
    let books = db
        .import_workspace(&seed.join("workspace/data"))
        .unwrap()
        .books;
    let book = books
        .into_iter()
        .find(|&b| db.tree(b).unwrap().iter().any(|d| d.title == "Planets"))
        .unwrap();
    let cards = db.due_cards(book).unwrap();
    assert_eq!(cards.len(), 2);
    let front = cards.iter().find(|c| c.direction == "forward").unwrap();
    let back = cards.iter().find(|c| c.direction == "reverse").unwrap();
    assert_eq!(front.prompt.as_deref(), Some("Red planet?"));
    assert_eq!(front.content, "Mars\n火星");
    assert_eq!(back.prompt.as_deref(), Some(front.content.as_str()));
    assert_eq!(back.content, "Red planet?");
    let result = db.study_card(rate(book, front, "again", false)).unwrap();
    assert_eq!(result.buried, std::slice::from_ref(&back.id));
    assert!(db.study_card(rate(book, back, "good", false)).is_err());
    assert!(db.due_cards(book).unwrap().is_empty());
    let cards = db.cards(book).unwrap().cards;
    let sibling = cards.iter().find(|c| c.id == back.id).unwrap();
    assert!(sibling.sibling_buried && !sibling.eligible && !sibling.early);
    let waiting = cards.iter().find(|c| c.id == front.id).unwrap();
    assert!(waiting.early);
    let snapshot = tmp.path().join("snapshot");
    db.export_snapshot(book, &snapshot).unwrap();
    let mut before = Store::open(":memory:").unwrap();
    let books = before.import_workspace(&snapshot).unwrap().books;
    assert!(
        books
            .iter()
            .any(|&b| before.due_cards(b).unwrap().len() == 2)
    );
    for folder in [&resume, &finished] {
        fs::create_dir_all(folder.join("workspace")).unwrap();
    }
    db.export_current(book, &resume.join("workspace/data"))
        .unwrap();
    let graduated = db.study_card(rate(book, waiting, "good", true)).unwrap();
    assert!(graduated.buried.is_empty());
    db.export_current(book, &finished.join("workspace/data"))
        .unwrap();
    let until = sibling.buried_until.to_string();
    native(&finished, "finished", &[&front.id, &back.id, &until]);
    let state = |folder: &Path| {
        serde_json::from_slice::<Value>(&fs::read(folder.join("state.json")).unwrap()).unwrap()
    };
    let actual = state(&finished);
    assert_eq!(actual["due"], graduated.due);
    native(
        &resume,
        "resume",
        &[
            &front.id,
            &back.id,
            &until,
            &actual["lastReview"].to_string(),
        ],
    );
    let control = state(&resume);
    for (key, expected) in control.as_object().unwrap() {
        if matches!(key.as_str(), "stability" | "difficulty") {
            assert!((expected.as_f64().unwrap() - actual[key].as_f64().unwrap()).abs() < 1e-10);
        } else {
            assert_eq!(&actual[key], expected, "{key}");
        }
    }
}
