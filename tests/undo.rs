use obobsang::{Draft, Error, Store, blocks::Edit};

#[test]
fn restore_replays_structural_edits_and_protects_concurrent_changes() {
    let db = Store::open(":memory:").unwrap();
    let id = db
        .create(
            1,
            Draft {
                title: "编辑测试".into(),
                body: "第一段\n\n第二段".into(),
            },
        )
        .unwrap();
    let start = db.document(id, 1).unwrap();
    let first = db
        .edit(
            id,
            1,
            vec![
                Edit::Text {
                    path: vec![1, 0],
                    text: "第二段更新".into(),
                },
                Edit::Heading { index: 1, level: 2 },
                Edit::Move { index: 1, to: 0 },
            ],
        )
        .unwrap();
    let moved = db.document(id, first).unwrap();
    let second = db
        .edit(
            id,
            first,
            vec![
                Edit::Format {
                    path: vec![0, 0],
                    start: 0,
                    end: 2,
                    style: "strong".into(),
                },
                Edit::Bookmark {
                    index: Some(0),
                    label: "重要".into(),
                },
            ],
        )
        .unwrap();
    let formatted = db.document(id, second).unwrap();
    let back1 = db.restore(id, second, first).unwrap();
    assert_eq!(db.document(id, back1).unwrap(), moved);
    assert!(db.markers(None, false).unwrap().is_empty());
    let back2 = db.restore(id, back1, 1).unwrap();
    assert_eq!(db.document(id, back2).unwrap(), start);
    let forward1 = db.restore(id, back2, back1).unwrap();
    assert_eq!(db.document(id, forward1).unwrap(), moved);
    let forward2 = db.restore(id, forward1, second).unwrap();
    assert_eq!(db.document(id, forward2).unwrap(), formatted);
    assert_eq!(db.markers(None, false).unwrap()[0].label, "重要");

    let latest = db
        .edit(
            id,
            forward2,
            vec![Edit::Insert {
                index: 0,
                text: "来自另一个窗口".into(),
                level: 0,
            }],
        )
        .unwrap();
    assert!(matches!(
        db.restore(id, forward2, forward1),
        Err(Error::Conflict)
    ));
    assert_eq!(db.get(id).unwrap().revision, latest);
    assert!(db.get(id).unwrap().body.starts_with("来自另一个窗口"));
}

#[test]
fn restores_share_the_thirty_revision_limit_with_edits() {
    let db = Store::open(":memory:").unwrap();
    let id = db
        .create(
            1,
            Draft {
                title: "保留上限".into(),
                body: "0".into(),
            },
        )
        .unwrap();
    for revision in 1..=30 {
        db.edit(
            id,
            revision,
            vec![Edit::Text {
                path: vec![0, 0],
                text: revision.to_string(),
            }],
        )
        .unwrap();
    }
    let current = db.restore(id, 31, 30).unwrap();
    assert_eq!(db.get(id).unwrap().body, "29");
    let versions = db.history(id).unwrap();
    assert_eq!(versions.len(), 30);
    assert_eq!(versions.last().unwrap().revision, current - 30);
    assert!(db.restore(id, current, 1).is_err());
    assert_eq!(db.get(id).unwrap().revision, current);
    db.restore(id, current, 31).unwrap();
    assert_eq!(db.get(id).unwrap().body, "30");
}
