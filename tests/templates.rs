use obobsang::Store;
use std::fs;
use tempfile::tempdir;

fn import(db: &mut Store, files: &[(&str, &[u8])]) -> i64 {
    let root = tempdir().unwrap();
    let data = root.path().join("data");
    fs::create_dir_all(data.join("book/.siyuan")).unwrap();
    fs::write(data.join("book/.siyuan/conf.json"), r#"{"name":"日志"}"#).unwrap();
    for (path, content) in files {
        let path = data.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }
    db.import_workspace(root.path()).unwrap().books[0]
}

#[test]
fn templates_stay_in_workspace_and_export_unrendered() {
    let mut db = Store::open(":memory:").unwrap();
    let source = "\u{feff}# 日志\n.action{now | date \"2006-01-02 15:04:05\"}\n";
    let path = "templates/日程/每日.MD";
    let book = import(
        &mut db,
        &[
            (path, source.as_bytes()),
            ("templates/README.md", b"ignore"),
            ("templates/.hidden/a.md", b"ignore"),
            ("templates/notes.txt", b"ignore"),
            ("assets/not-a-template.md", b"secret"),
            ("templates/simple.md", b"# Title\n{{literal}}"),
        ],
    );
    let other = import(&mut db, &[(path, b"other")]);
    let list = db.templates(book).unwrap();
    assert_eq!(list.len(), 2);
    assert_eq!(
        db.render_template(book, list[0].id).unwrap(),
        "# Title\n{{literal}}"
    );
    let item = &list[1];
    assert_eq!(item.path, path);
    let rendered = db.render_template(book, item.id).unwrap();
    let timestamp = rendered
        .strip_prefix("# 日志\n")
        .unwrap()
        .strip_suffix('\n')
        .unwrap();
    assert_eq!(timestamp.len(), 19);
    assert_eq!(timestamp.replace(|c: char| c.is_ascii_digit(), ""), "-- ::");
    assert!(db.render_template(other, item.id).is_err());
    assert!(db.render_template(1, item.id).is_err());
    let asset = db
        .resources(book)
        .unwrap()
        .into_iter()
        .find(|entry| entry.path.starts_with("assets/"))
        .unwrap();
    assert!(db.render_template(book, asset.id).is_err());
    let root = tempdir().unwrap();
    let output = root.path().join("copy");
    db.export_current(book, &output).unwrap();
    assert_eq!(fs::read_to_string(output.join(path)).unwrap(), source);
    let copy = db.import_workspace(&output).unwrap().books[0];
    assert_eq!(db.templates(copy).unwrap().len(), 2);
}

#[test]
fn invalid_or_unsupported_templates_fail_without_returning_partial_text() {
    let mut db = Store::open(":memory:").unwrap();
    let book = import(
        &mut db,
        &[
            ("templates/unfinished.md", b"start .action{now"),
            (
                "templates/unsupported.md",
                br#".action{now | date "2006"} .action{queryBlocks "SELECT 1"}"#,
            ),
            (
                "templates/filter.md",
                br#".action{now | date "2006" | other "01"}"#,
            ),
            (
                "templates/unsupported-layout.md",
                br#".action{now | date "Monday"}"#,
            ),
            ("templates/binary.md", &[0xff]),
            ("templates/null.md", b"bad\0"),
        ],
    );
    let files = db.templates(book).unwrap();
    assert_eq!(files.len(), 6);
    for file in files {
        assert!(db.render_template(book, file.id).is_err(), "{}", file.path);
    }
}
