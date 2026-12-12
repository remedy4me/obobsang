use obobsang::{Draft, Store, blocks::Edit, tags::TagChange};
use serde_json::{Value, json};

fn rename(old: &str, new: &str) -> TagChange {
    TagChange::Rename {
        old: old.into(),
        new: new.into(),
    }
}
fn remove(labels: &[&str]) -> TagChange {
    TagChange::Remove {
        labels: labels.iter().map(|s| s.to_string()).collect(),
    }
}
fn tag(label: &str) -> Value {
    json!({"Type":"NodeTextMark","TextMarkType":"tag","TextMarkTextContent":label})
}
fn doc(key: &str, labels: &str, nodes: Vec<Value>) -> String {
    let mut root = json!({"Type":"NodeDocument","ID":key,"Spec":"2",
        "Properties":{"title":format!("标题 {key}"),"custom-x":"保持"},
        "Children":[{"Type":"NodeBlockquote","ID":format!("{key}-quote"),"Children":[
            {"Type":"NodeParagraph","ID":format!("{key}-body"),"Properties":{"bookmark":"keep"},
             "Children":nodes}]}]});
    if !labels.is_empty() {
        root["Properties"]["tags"] = json!(labels);
    }
    root.to_string()
}
fn add(db: &mut Store, book: i64, key: &str) -> i64 {
    db.import(book, vec![doc(key, "", vec![tag("review")])])
        .unwrap()[0]
}
fn mark(db: &Store, id: i64, revision: i64) {
    db.edit(
        id,
        revision,
        vec![Edit::Bookmark {
            index: None,
            label: "changed".into(),
        }],
    )
    .unwrap();
}
fn labels(db: &Store, book: i64) -> Vec<(String, String)> {
    let mut pairs: Vec<_> = db
        .markers(Some(book), true)
        .unwrap()
        .into_iter()
        .map(|m| (m.block, m.label))
        .collect();
    pairs.sort();
    pairs
}

#[test]
fn scoped_rename_matches_case_and_path_boundaries_and_preserves_inline_styles() {
    let mut db = Store::open(":memory:").unwrap();
    let other = db.add_book("其他").unwrap();
    let styled = json!({"Type":"NodeTextMark","TextMarkType":"strong tag em","TextMarkTextContent":"review/开发",
        "Properties":{"style":"color:blue;"}});
    let plain = json!({"Type":"NodeText","Data":"review"});
    let untagged =
        json!({"Type":"NodeTextMark","TextMarkType":"strong","TextMarkTextContent":"review"});
    let raw = doc(
        "one",
        "review,review/docs,review-more,xreview,Review",
        vec![
            tag("review"),
            styled.clone(),
            tag("reviewer"),
            tag("Review"),
            plain.clone(),
            untagged.clone(),
        ],
    );
    let a = db.import(1, vec![raw.clone()]).unwrap()[0];
    let b = add(&mut db, other, "two");
    let deleted = add(&mut db, 1, "gone");
    db.trash(deleted, 1, true).unwrap();
    let plain_note = db
        .create(
            1,
            Draft {
                title: "纯文本".into(),
                body: "#review#".into(),
            },
        )
        .unwrap();
    let change = rename("review", "active");
    let p = db.preview_tags(Some(1), &change).unwrap();
    assert_eq!((p.notes.len(), p.total), (1, 4));
    let hit = &p.notes[0];
    assert_eq!((hit.id, hit.book, hit.revision, hit.count), (a, 1, 1, 4));
    assert_eq!(hit.title, "标题 one");
    assert_eq!(db.get(a).unwrap().revision, 1);
    assert!(db.history(a).unwrap().is_empty());
    let all = db.preview_tags(None, &change).unwrap();
    assert_eq!((all.notes.len(), all.total), (2, 5));
    let batch = db.apply_tags(Some(1), &change, &p.token).unwrap();
    assert_eq!((batch.documents, batch.total), (1, 4));
    assert_eq!(db.get(b).unwrap().revision, 1);
    assert_eq!(db.get(deleted).unwrap().revision, 2);
    assert!(!db.get(plain_note).unwrap().structured);
    assert_eq!(db.original(a).unwrap(), raw);
    let after = db.document(a, 2).unwrap();
    assert_eq!(
        after["Properties"]["tags"],
        "active,active/docs,review-more,xreview,Review"
    );
    assert_eq!(after["Properties"]["custom-x"], "保持");
    let block = &after["Children"][0]["Children"][0];
    let mut updated = styled;
    updated["TextMarkTextContent"] = json!("active/开发");
    assert_eq!(
        block["Children"],
        json!([
            tag("active"),
            updated,
            tag("reviewer"),
            tag("Review"),
            plain,
            untagged
        ])
    );
    assert_eq!(db.markers(Some(1), false).unwrap()[0].label, "keep");
    assert!(labels(&db, 1).contains(&("one".into(), "active/docs".into())));
    assert!(labels(&db, 1).contains(&("one-body".into(), "active/开发".into())));
    assert_eq!(db.history(a).unwrap()[0].revision, 1);
    assert_eq!(db.list(Some(1), false, "active/开发", 0).unwrap()[0].id, a);
    assert!(
        db.list(Some(1), false, "review/开发", 0)
            .unwrap()
            .is_empty()
    );
    let hits = db
        .search(Some(1), "", "NodeParagraph", "active", None)
        .unwrap()
        .hits;
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].block, "one-body");
    assert_eq!(db.preview_tags(None, &change).unwrap().notes[0].id, b);
}

#[test]
fn remove_is_exact_for_document_and_body_tags_and_does_not_drop_neighbors() {
    let mut db = Store::open(":memory:").unwrap();
    let before = json!({"Type":"NodeText","Data":"开始"});
    let after = json!({"Type":"NodeText","Data":"结束"});
    let raw = doc(
        "a",
        "review,review/docs,done",
        vec![
            before.clone(),
            tag("done"),
            tag("review"),
            tag("review/docs"),
            tag("reviewed"),
            after.clone(),
        ],
    );
    let id = db.import(1, vec![raw.clone()]).unwrap()[0];
    let change = remove(&["review", "done"]);
    let preview = db.preview_tags(None, &change).unwrap();
    assert_eq!(preview.total, 4);
    let batch = db.apply_tags(None, &change, &preview.token).unwrap();
    assert_eq!((batch.documents, batch.total), (1, 4));
    let root = db.document(id, 2).unwrap();
    assert_eq!(root["Properties"]["tags"], "review/docs");
    assert_eq!(
        root["Children"][0]["Children"][0]["Children"],
        json!([before, tag("review/docs"), tag("reviewed"), after])
    );
    assert_eq!(
        labels(&db, 1),
        [
            ("a".into(), "review/docs".into()),
            ("a-body".into(), "review/docs".into()),
            ("a-body".into(), "reviewed".into())
        ]
    );
    assert_eq!(db.undo_tags(&batch.undo).unwrap(), 1);
    assert_eq!(
        db.document(id, 3).unwrap(),
        serde_json::from_str::<Value>(&raw).unwrap()
    );
}

#[test]
fn escaped_document_only_tags_and_body_tags_are_searchable_across_books_after_restart_and_undo() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("batch.sqlite");
    let mut db = Store::open(&path).unwrap();
    let other = db.add_book("另一本").unwrap();
    let a = db
        .import(
            1,
            vec![doc(
                "a",
                "R&amp;D/甲",
                vec![json!({"Type":"NodeText","Data":"无行内标签"})],
            )],
        )
        .unwrap()[0];
    let b = db
        .import(other, vec![doc("b", "", vec![tag("R&amp;D/乙")])])
        .unwrap()[0];
    let original = [db.document(a, 1).unwrap(), db.document(b, 1).unwrap()];
    let hits = db
        .search(Some(1), "", "NodeDocument", "R&D", None)
        .unwrap()
        .hits;
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].block, "a");
    let change = rename("R&D", "A&B");
    let p = db.preview_tags(None, &change).unwrap();
    assert_eq!(p.total, 2);
    let batch = db.apply_tags(None, &change, &p.token).unwrap();
    assert_eq!((batch.documents, batch.total), (2, 2));
    assert_eq!(
        db.document(a, 2).unwrap()["Properties"]["tags"],
        "A&amp;B/甲"
    );
    assert_eq!(labels(&db, other), [("b-body".into(), "A&B/乙".into())]);
    assert_eq!(
        db.search(None, "", "NodeDocument", "A&B", None)
            .unwrap()
            .hits
            .len(),
        2
    );
    assert!(
        db.search(None, "", "", "R&D", None)
            .unwrap()
            .hits
            .is_empty()
    );
    drop(db);
    let db = Store::open(path).unwrap();
    assert_eq!(db.undo_tags(&batch.undo).unwrap(), 2);
    assert!(db.undo_tags(&batch.undo).is_err());
    for (i, id) in [a, b].iter().enumerate() {
        assert_eq!(db.document(*id, 3).unwrap(), original[i]);
        assert_eq!(db.history(*id).unwrap().len(), 2);
    }
    assert_eq!(
        db.search(None, "", "NodeDocument", "R&D", None)
            .unwrap()
            .hits
            .len(),
        2
    );
    assert!(
        db.search(None, "", "", "A&B", None)
            .unwrap()
            .hits
            .is_empty()
    );
    assert_eq!(labels(&db, 1), [("a".into(), "R&D/甲".into())]);
    db.restore(b, 3, 2).unwrap();
    assert_eq!(labels(&db, other), [("b-body".into(), "A&B/乙".into())]);
}

#[test]
fn preview_binds_the_exact_request_and_scope_even_when_matched_notes_are_identical() {
    let mut db = Store::open(":memory:").unwrap();
    let a = add(&mut db, 1, "one");
    let change = rename("review", "active");
    let preview = db.preview_tags(Some(1), &change).unwrap();
    assert!(db.apply_tags(None, &change, &preview.token).is_err());
    assert!(
        db.apply_tags(Some(1), &rename("review", "another"), &preview.token)
            .is_err()
    );
    assert!(
        db.apply_tags(Some(1), &remove(&["review"]), &preview.token)
            .is_err()
    );
    for invalid in ["", "invalid", &format!("{}x", preview.token)] {
        assert!(db.apply_tags(Some(1), &change, invalid).is_err());
        assert!(db.undo_tags(invalid).is_err());
    }
    assert_eq!(db.get(a).unwrap().revision, 1);
    assert!(db.history(a).unwrap().is_empty());
    let applied = db.apply_tags(Some(1), &change, &preview.token).unwrap();
    assert!(db.apply_tags(Some(1), &change, &preview.token).is_err());
    assert!(db.undo_tags(&preview.token).is_err());
    assert_eq!(db.undo_tags(&applied.undo).unwrap(), 1);
    // Undo restores content under a newer revision. A stale preview stays stale.
    assert!(db.apply_tags(Some(1), &change, &preview.token).is_err());
}

#[test]
fn stale_previews_reject_changed_added_or_disappearing_matches_before_writing() {
    let mut db = Store::open(":memory:").unwrap();
    let a = add(&mut db, 1, "a");
    let b = add(&mut db, 1, "b");
    let change = rename("review", "active");
    let p = db.preview_tags(None, &change).unwrap();
    mark(&db, b, 1);
    assert!(db.apply_tags(None, &change, &p.token).is_err());
    let p = db.preview_tags(None, &change).unwrap();
    let extra = add(&mut db, 1, "extra");
    assert!(db.apply_tags(None, &change, &p.token).is_err());
    let p = db.preview_tags(None, &change).unwrap();
    db.trash(extra, 1, true).unwrap();
    assert!(db.apply_tags(None, &change, &p.token).is_err());
    assert_eq!(db.get(a).unwrap().revision, 1);
    assert!(db.history(a).unwrap().is_empty());
    assert_eq!(db.get(b).unwrap().revision, 2);
    assert_eq!(db.history(b).unwrap().len(), 1);
    assert_eq!(db.preview_tags(None, &change).unwrap().total, 2);
    assert!(db.list(None, false, "active", 0).unwrap().is_empty());
}

#[test]
fn undo_is_atomic_if_any_changed_document_has_a_new_revision() {
    let mut db = Store::open(":memory:").unwrap();
    let a = add(&mut db, 1, "a");
    let b = add(&mut db, 1, "b");
    let change = rename("review", "active");
    let p = db.preview_tags(None, &change).unwrap();
    let applied = db.apply_tags(None, &change, &p.token).unwrap();
    mark(&db, b, 2);
    let before = [db.document(a, 2).unwrap(), db.document(b, 3).unwrap()];
    assert!(db.undo_tags(&applied.undo).is_err());
    assert_eq!(db.document(a, 2).unwrap(), before[0]);
    assert_eq!(db.document(b, 3).unwrap(), before[1]);
    assert_eq!(db.history(a).unwrap().len(), 1);
    assert_eq!(db.history(b).unwrap().len(), 2);
    assert_eq!(db.list(None, false, "active", 0).unwrap().len(), 2);
    assert!(db.list(None, false, "review", 0).unwrap().is_empty());
}

#[test]
fn failed_second_write_rolls_back_history_fts_and_tags_and_keeps_preview_valid() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tags.sqlite");
    let mut db = Store::open(&path).unwrap();
    let a = add(&mut db, 1, "a");
    let b = add(&mut db, 1, "b");
    let change = rename("review", "active");
    let p = db.preview_tags(None, &change).unwrap();
    let conn = rusqlite::Connection::open(path).unwrap();
    conn.execute_batch(
        "CREATE TRIGGER fail_tag_write BEFORE UPDATE OF body ON notes
        WHEN EXISTS(SELECT 1 FROM notes WHERE revision=2)
        BEGIN SELECT RAISE(ABORT,'second tag write'); END;",
    )
    .unwrap();
    assert!(db.apply_tags(None, &change, &p.token).is_err());
    for note in [a, b] {
        assert_eq!(db.get(note).unwrap().revision, 1);
        assert!(db.history(note).unwrap().is_empty());
    }
    assert!(db.list(None, false, "active", 0).unwrap().is_empty());
    assert_eq!(db.list(None, false, "review", 0).unwrap().len(), 2);
    assert_eq!(
        labels(&db, 1),
        [
            ("a-body".into(), "review".into()),
            ("b-body".into(), "review".into()),
        ]
    );
    conn.execute_batch("DROP TRIGGER fail_tag_write").unwrap();
    let batch = db.apply_tags(None, &change, &p.token).unwrap();
    assert_eq!(batch.documents, 2);
    // A failure after the first restore must leave the whole undo group
    // available for retry, including the already visited document.
    conn.execute_batch(
        "CREATE TRIGGER fail_tag_undo BEFORE UPDATE OF body ON notes
        WHEN EXISTS(SELECT 1 FROM notes WHERE revision=3)
        BEGIN SELECT RAISE(ABORT,'second tag restore'); END;",
    )
    .unwrap();
    assert!(db.undo_tags(&batch.undo).is_err());
    for note in [a, b] {
        assert_eq!(db.get(note).unwrap().revision, 2);
        assert_eq!(db.history(note).unwrap().len(), 1);
    }
    assert_eq!(db.list(None, false, "active", 0).unwrap().len(), 2);
    conn.execute_batch("DROP TRIGGER fail_tag_undo").unwrap();
    assert_eq!(db.undo_tags(&batch.undo).unwrap(), 2);
    assert_eq!(db.list(None, false, "review", 0).unwrap().len(), 2);
}

#[test]
fn invalid_paths_lists_and_empty_change_sets_never_write() {
    let mut db = Store::open(":memory:").unwrap();
    let a = add(&mut db, 1, "one");
    for bad in [
        "",
        " ",
        "/",
        "/prefix",
        "suffix/",
        "a//b",
        "a/ /b",
        " x",
        "x ",
        "a,b",
        "#tag#",
        "a\nb",
        "a\0b",
        &"中".repeat(342),
    ] {
        for action in [
            rename(bad, "new"),
            rename("review", bad),
            remove(&["review", bad]),
        ] {
            assert!(
                db.preview_tags(None, &action).is_err(),
                "accepted invalid label {bad:?}"
            );
        }
    }
    let many = |count| TagChange::Remove {
        labels: std::iter::once("review".into())
            .chain((1..count).map(|n| format!("label{n}")))
            .collect(),
    };
    assert_eq!(db.preview_tags(None, &many(500)).unwrap().total, 1);
    assert_eq!(
        db.preview_tags(None, &rename("review", &"x".repeat(1024)))
            .unwrap()
            .total,
        1
    );
    for action in [
        rename("review", "review"),
        rename("missing", "new"),
        remove(&[]),
        remove(&["review", "review"]),
        many(501),
    ] {
        assert!(db.preview_tags(None, &action).is_err());
    }
    assert!(db.preview_tags(Some(999), &remove(&["review"])).is_err());
    assert_eq!(db.get(a).unwrap().revision, 1);
    assert!(db.history(a).unwrap().is_empty());
}
