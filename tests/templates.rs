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
                br#".action{now | date "MST"}"#,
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

#[test]
fn week_year_and_local_time_pipelines() {
    let source = r#".action{ $d := toDate "2006-01-02 15:04:05" "2021-01-03 12:03:02" -}
.action{$d | ISOYear} W.action{$d | ISOWeek} .action{$d | ISOMonth} .action{$d | Weekday} .action{$d | WeekdayCN} .action{$d | WeekdayCN2}
.action{$d | ISOWeekDate 1 | htmlDate} .action{$d | ISOWeekDate 4 | date "20060102"}
.action{$d | dateModify "-2h3m2s" | date "Monday January 2 2006 3:4:5 PM"} .action{ parseTime "2024-02-29" | date "002" }
.action{ $today := now | date "20060102150405" }.action{$today} .action{date "20060102150405" now}"#;
    let mut db = Store::open(":memory:").unwrap();
    let book = import(&mut db, &[("templates/week.md", source.as_bytes())]);
    let id = db.templates(book).unwrap()[0].id;
    let result = db.render_template(book, id).unwrap();
    let (text, times) = result.rsplit_once('\n').unwrap();
    assert_eq!(
        text,
        "2020 W53 12 0 日 天\n2020-12-28 20201231\nSunday January 3 2021 10:0:0 AM 060"
    );
    let (first, second) = times.split_once(' ').unwrap();
    assert_eq!(first, second);
    assert_eq!(first.len(), 14);
}

#[test]
fn document_variables_are_read_only_scoped_and_never_reinterpreted() {
    let mut db = Store::open(":memory:").unwrap();
    let source = ".action{.title} .action{.id} .action{.rootID} .action{.parentID} .action{.name} .action{.alias} .action{.hPath}";
    let book=import(&mut db,&[
        ("templates/doc.md",source.as_bytes()),
        ("book/parent.sy",br#"{"Spec":"2","ID":"parent","Type":"NodeDocument","Properties":{"title":"Parent"},"Children":[]}"#),
        ("book/parent/child.sy",br#"{"Spec":"2","ID":"child","Type":"NodeDocument","Properties":{"title":"Child","name":"a&amp;b","alias":".action{now}"},"Children":[]}"#)
    ]);
    let note = db
        .tree(book)
        .unwrap()
        .into_iter()
        .find(|n| n.title == "Child")
        .unwrap()
        .id;
    let resource = db.templates(book).unwrap()[0].id;
    let before = db.document(note, 1).unwrap();
    assert_eq!(
        db.render_template_for(book, resource, Some(note)).unwrap(),
        "Child child child parent a&b .action{now} /Parent/Child"
    );
    assert_eq!(before, db.document(note, 1).unwrap());
    assert!(db.render_template(book, resource).is_err());
    let other = db
        .create(
            1,
            obobsang::Draft {
                title: "other".into(),
                body: "".into(),
            },
        )
        .unwrap();
    assert!(db.render_template_for(book, resource, Some(other)).is_err());
    let plain = db
        .create(
            book,
            obobsang::Draft {
                title: "local".into(),
                body: "text".into(),
            },
        )
        .unwrap();
    assert!(db.render_template_for(book, resource, Some(plain)).is_err());
    assert!(!db.get(plain).unwrap().structured);
    db.trash(note, 1, true).unwrap();
    assert!(db.render_template_for(book, resource, Some(note)).is_err());
}

#[test]
fn malformed_or_unsafe_expressions_cannot_fall_back_to_current_time() {
    let mut db = Store::open(":memory:").unwrap();
    let mut files = vec![];
    for (i, expr) in [
        r#"parseTime "2023-02-29" | htmlDate"#,
        r#"toDate "2006-01-02" "2024-02-30" | htmlDate"#,
        r#"now | dateModify "1d" | htmlDate"#,
        r#"now | ISOWeekDate 8 | htmlDate"#,
        r#"httpGet "https://example.com""#,
        r#"readFile "/tmp/file""#,
        r#"env "HOME""#,
        r#"$undefined"#,
        r#"now | date "2006" | other"#,
        r#".constructor"#,
        r#"now | dateModify "9223372036854775807h" | htmlDate"#,
        r#"now | ISOWeekDate 3"#,
    ]
    .iter()
    .enumerate()
    {
        files.push((
            format!("templates/{i}.md"),
            format!("start .action{{{expr}}} end"),
        ));
    }
    let items: Vec<_> = files
        .iter()
        .map(|(path, text)| (path.as_str(), text.as_bytes()))
        .collect();
    let book = import(&mut db, &items);
    for item in db.templates(book).unwrap() {
        assert!(db.render_template(book, item.id).is_err(), "{}", item.path)
    }
}
