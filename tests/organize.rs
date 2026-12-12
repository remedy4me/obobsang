use obobsang::{Draft, Store, blocks::Edit};
use tempfile::tempdir;

#[test]
fn daily_identity_and_markers_survive_round_trip() {
    let s = Store::open(":memory:").unwrap();
    for invalid in [
        "2023-02-29",
        "2024-13-01",
        "2024-04-31",
        "2024-2-3",
        "2024/12/01",
    ] {
        assert!(s.daily(1, invalid).is_err());
    }
    let date = "2024-02-29";
    let id = s.daily(1, date).unwrap();
    assert_eq!(s.tree(1).unwrap().len(), 4);
    let rev = s.get(id).unwrap().revision;
    let rev = s
        .edit(
            id,
            rev,
            vec![Edit::Bookmark {
                index: None,
                label: "整篇".into(),
            }],
        )
        .unwrap();
    let rev = s
        .save(
            id,
            rev,
            Draft {
                title: "更名".into(),
                body: "测试".into(),
            },
        )
        .unwrap();
    assert_eq!(s.daily(1, date).unwrap(), id);
    let rev = s
        .edit(
            id,
            rev,
            vec![
                Edit::Bookmark {
                    index: Some(0),
                    label: "一段".into(),
                },
                Edit::Tag {
                    index: 0,
                    label: "#学习/计划#".into(),
                },
            ],
        )
        .unwrap();
    let block = s.document(id, rev).unwrap()["Children"][0]["ID"].clone();
    let book = s.add_book("另一本").unwrap();
    assert_ne!(s.daily(book, date).unwrap(), id);
    assert!(s.markers(Some(book), false).unwrap().is_empty());
    let dir = tempdir().unwrap();
    let out = dir.path().join("copy");
    s.export_current(1, &out).unwrap();
    let mut other = Store::open(":memory:").unwrap();
    let report = other.import_workspace(&out).unwrap();
    let restored = other.daily(report.books[0], date).unwrap();
    assert_eq!(other.get(restored).unwrap().title, "更名");
    let tags = other.markers(None, true).unwrap();
    assert_eq!(tags[0].label, "学习/计划");
    assert_eq!(tags[0].block, block);
    let marks = other.markers(None, false).unwrap();
    assert_eq!(marks.len(), 2);
    assert!(marks.iter().any(|m| m.label == "一段" && m.block == block));
    let next = s
        .edit(
            id,
            rev,
            vec![Edit::Bookmark {
                index: Some(0),
                label: String::new(),
            }],
        )
        .unwrap();
    assert_eq!(s.markers(None, false).unwrap().len(), 1);
    let next = s.restore(id, next, rev).unwrap();
    assert_eq!(s.markers(None, false).unwrap().len(), 2);
    s.trash(id, next, true).unwrap();
    assert!(s.markers(None, true).unwrap().is_empty());
}

#[test]
fn daily_path_from_notebook_settings() {
    for (path, valid) in [
        (r#"/日记/{{now | date "20060102"}}"#, true),
        ("/日记/{{custom}}", false),
    ] {
        let root = tempdir().unwrap();
        let dir = root.path().join("data/book/.siyuan");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("conf.json"),
            serde_json::json!({"name":"日志","dailyNoteSavePath":path}).to_string(),
        )
        .unwrap();
        let mut s = Store::open(":memory:").unwrap();
        let book = s.import_workspace(root.path()).unwrap().books[0];
        let result = s.daily(book, "2024-01-02");
        if valid {
            assert_eq!(s.get(result.unwrap()).unwrap().title, "20240102");
            assert_eq!(s.tree(book).unwrap().len(), 2);
        } else {
            assert!(result.is_err());
            assert!(s.tree(book).unwrap().is_empty());
        }
    }
}
