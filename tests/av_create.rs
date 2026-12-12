use obobsang::{
    Draft, Error, Store,
    av::{CellEdit, DatabaseSource as Source, OptionEdit},
    book_state::Change,
};
use serde_json::{Value, json};
use std::{fs, path::Path};
const BOOK: &str = "20261027110000-box0001";
const DOC: &str = "20261027110100-doc0001";
fn seed(root: &Path) {
    let book = root.join(BOOK);
    fs::create_dir_all(book.join(".siyuan")).unwrap();
    fs::write(book.join(".siyuan/conf.json"), r#"{"name":"项目"}"#).unwrap();
    fs::write(book.join(format!("{DOC}.sy")),json!({"ID":DOC,"Type":"NodeDocument","Spec":"2","Properties":{"id":DOC,"title":"文档","x":"保留"},"Children":[{"ID":"20261027110101-par0001","Type":"NodeParagraph","Children":[{"Type":"NodeText","Data":"正文"}]}]}).to_string()).unwrap();
}
fn create() -> Source {
    Source::Create {
        name: "任务".into(),
        primary: "事项".into(),
        select: "状态".into(),
    }
}
fn existing(file: i64, file_revision: i64, view: &str) -> Source {
    Source::Existing {
        file,
        file_revision,
        view: view.into(),
    }
}
fn draft(db: &Store, book: i64) -> i64 {
    db.create(
        book,
        Draft {
            title: "草稿".into(),
            body: "第一段\n\n第二段".into(),
        },
    )
    .unwrap()
}
#[test]
fn create_in_import_and_link_another_view_to_a_plain_draft() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("input");
    seed(&path);
    let mut db = Store::open(":memory:").unwrap();
    let report = db.import_workspace(&path).unwrap();
    let book = report.books[0];
    let note = db.tree(book).unwrap()[0].id;
    let before = db.original(note).unwrap();
    let initial = db.preview_local_sync(book, &path).unwrap();
    let inserted = db.insert_database(note, 1, 0, create()).unwrap();
    assert_eq!(inserted.revision, 2);
    assert_eq!(db.original(note).unwrap(), before);
    let doc = db.document(note, 2).unwrap();
    assert_eq!(doc["Children"][0]["Type"], "NodeAttributeView");
    assert_eq!(doc["Properties"]["x"], "保留");
    assert_eq!(doc["Children"][1]["Children"][0]["Data"], "正文");
    let file = inserted.file;
    let view = db.database_view(note, 2, &inserted.block).unwrap();
    assert!(view.explicit);
    assert_eq!(view.view, inserted.view);
    let t = db.table(file).unwrap();
    assert!(t.rows.is_empty() && t.can_add_row && t.row_actions.add && t.row_actions.manage);
    assert_eq!(
        t.columns
            .iter()
            .map(|c| c.name.as_str())
            .collect::<Vec<_>>(),
        ["事项", "状态"]
    );
    let row = db.add_table_row(file, 1, "整理").unwrap();
    let field = t.columns[1].id.clone();
    db.edit_table_option(
        file,
        2,
        &field,
        OptionEdit::Add {
            name: "完成".into(),
            color: "4".into(),
            desc: "".into(),
        },
    )
    .unwrap();
    db.save_table(
        file,
        3,
        vec![CellEdit {
            row,
            column: field,
            text: r#"["完成"]"#.into(),
        }],
    )
    .unwrap();
    let other = db.add_table_view(file, 4, "复核").unwrap();
    db.rename_database(file, 5, "工作清单").unwrap();
    let second = db.add_workspace_book(report.workspace, "工作").unwrap();
    let plain = draft(&db, second);
    let cat = db.database_catalog(plain, 1).unwrap();
    assert_eq!(cat.blocks, 2);
    assert_eq!(cat.databases[0].name, "工作清单");
    assert_eq!(cat.databases[0].views.len(), 2);
    assert!(!db.get(plain).unwrap().structured);
    let mirror = db
        .insert_database(plain, 1, 1, existing(file, 6, &other))
        .unwrap();
    assert_eq!(
        db.database_view(plain, 2, &mirror.block).unwrap().view,
        other
    );
    assert_eq!(
        db.database_view(note, 2, &inserted.block).unwrap().view,
        inserted.view
    );
    let table = db.table(file).unwrap();
    assert_eq!(table.revision, 6);
    assert_eq!(table.rows[0].cells[1].text, "完成");
    let key = doc["Children"][0]["AttributeViewID"].as_str().unwrap();
    let av_path = format!("storage/av/{key}.json");
    let sync = db.preview_local_sync(book, &path).unwrap();
    assert_ne!(initial.token, sync.token);
    assert!(!sync.changes.iter().any(|c| c.path == av_path));
    let snap = temp.path().join("snapshot");
    db.export_snapshot(book, &snap).unwrap();
    assert!(!snap.join(&av_path).exists());
    assert_eq!(
        fs::read_to_string(snap.join(BOOK).join(format!("{DOC}.sy"))).unwrap(),
        before
    );
    let out = temp.path().join("current");
    db.export_current(book, &out).unwrap();
    let av: Value = serde_json::from_slice(&fs::read(out.join(&av_path)).unwrap()).unwrap();
    assert_eq!(av["name"], "工作清单");
    assert_eq!(av["id"], key);
    let mut db2 = Store::open(":memory:").unwrap();
    let re = db2.import_workspace(&out).unwrap();
    assert_eq!(re.books.len(), 2);
    for b in re.books {
        let doc = db2.tree(b).unwrap()[0].id;
        let item = db2.database_catalog(doc, 1).unwrap().databases.remove(0);
        assert_eq!(db2.table(item.file).unwrap().rows[0].cells[0].text, "整理");
    }
    db.restore(plain, 2, 1).unwrap();
    assert!(!db.get(plain).unwrap().structured);
    assert_eq!(db.get(plain).unwrap().body, "第一段\n\n第二段");
    assert_eq!(db.table(file).unwrap().revision, 6);
}
#[test]
fn single_book_private_path_and_hidden_books() {
    let temp = tempfile::tempdir().unwrap();
    seed(temp.path());
    let mut db = Store::open(":memory:").unwrap();
    let path = temp.path().join(BOOK);
    let report = db.import_workspace(&path).unwrap();
    let book = report.books[0];
    let note = db.tree(book).unwrap()[0].id;
    let ins = db.insert_database(note, 1, 1, create()).unwrap();
    let file = db
        .resources(book)
        .unwrap()
        .into_iter()
        .find(|f| f.id == ins.file)
        .unwrap();
    assert!(file.path.starts_with(&format!("{BOOK}/storage/av/")));
    let other = db.add_workspace_book(report.workspace, "其他").unwrap();
    let plain = draft(&db, other);
    assert!(db.database_catalog(plain, 1).unwrap().databases.is_empty());
    assert!(
        db.insert_database(plain, 1, 0, existing(ins.file, 1, &ins.view))
            .is_err()
    );
    assert!(!db.get(plain).unwrap().structured);
    let snap = temp.path().join("snapshot");
    db.export_snapshot(book, &snap).unwrap();
    assert!(!snap.join(&file.path).exists());
    let out = temp.path().join("out");
    db.export_current(book, &out).unwrap();
    assert!(out.join(file.path.split_once('/').unwrap().1).is_file());
    db.change_book(book, &db.book_catalog().unwrap().stamp, Change::Close)
        .unwrap();
    assert!(db.insert_database(note, 2, 0, create()).is_err());
    assert!(db.rename_database(file.id, 1, "不可用").is_err());
    db.change_book(book, &db.book_catalog().unwrap().stamp, Change::Open)
        .unwrap();
    assert_eq!(db.table(file.id).unwrap().name, "任务");
    db.trash(note, 2, true).unwrap();
    assert!(db.database_catalog(note, 3).is_err());
    assert!(db.insert_database(note, 3, 0, create()).is_err());
}
#[test]
fn stale_and_invalid_actions_leave_no_history_or_orphan_files() {
    let temp = tempfile::tempdir().unwrap();
    seed(temp.path());
    let path = temp.path().join("local.db");
    let mut db = Store::open(&path).unwrap();
    let book = db.import_workspace(&temp.path().join(BOOK)).unwrap().books[0];
    let note = draft(&db, book);
    let other = Store::open(&path).unwrap();
    let count = || db.resources(book).unwrap().len();
    let expected = count();
    assert!(db.insert_database(note, 1, 3, create()).is_err());
    assert!(
        db.insert_database(
            note,
            1,
            1,
            Source::Create {
                name: "x".into(),
                primary: "状态".into(),
                select: " 状态".into()
            }
        )
        .is_err()
    );
    assert_eq!(count(), expected);
    let sql = rusqlite::Connection::open(&path).unwrap();
    sql.execute_batch("CREATE TRIGGER refuse_revision BEFORE UPDATE ON notes BEGIN SELECT RAISE(ABORT,'injected'); END;").unwrap();
    assert!(db.insert_database(note, 1, 1, create()).is_err());
    assert_eq!(count(), expected);
    assert!(db.history(note).unwrap().is_empty());
    assert!(!db.get(note).unwrap().structured);
    sql.execute_batch("DROP TRIGGER refuse_revision").unwrap();
    let ins = other.insert_database(note, 1, 1, create()).unwrap();
    assert!(matches!(
        db.insert_database(note, 1, 1, create()),
        Err(Error::Conflict)
    ));
    assert_eq!(count(), expected + 1);
    other.rename_database(ins.file, 1, "复查").unwrap();
    assert!(matches!(
        db.insert_database(note, 2, 0, existing(ins.file, 1, &ins.view)),
        Err(Error::Conflict)
    ));
    assert!(matches!(
        db.rename_database(ins.file, 1, "过期"),
        Err(Error::Conflict)
    ));
    assert!(
        db.insert_database(note, 2, 0, existing(ins.file, 2, "missing"))
            .is_err()
    );
    assert!(db.rename_database(ins.file, 2, "  ").is_err());
    db.rename_database(ins.file, 2, "复查").unwrap();
    assert_eq!(db.table(ins.file).unwrap().revision, 2);
    assert_eq!(db.get(note).unwrap().revision, 2);
    assert_eq!(db.history(note).unwrap().len(), 1);
}

#[test]
fn scope_checks_block_foreign_and_ambiguous_destinations() {
    let temp = tempfile::tempdir().unwrap();
    let mut db = Store::open(":memory:").unwrap();
    let a = temp.path().join("a");
    let b = temp.path().join("b");
    seed(&a);
    fs::create_dir_all(b.join("other/.siyuan")).unwrap();
    fs::write(b.join("other/.siyuan/conf.json"), br#"{"name":"other"}"#).unwrap();
    let first = db.import_workspace(&a).unwrap().books[0];
    let second = db.import_workspace(&b).unwrap().books[0];
    let owner = db.tree(first).unwrap()[0].id;
    let outsider = draft(&db, second);
    let ins = db.insert_database(owner, 1, 1, create()).unwrap();
    let root = db.document(owner, 2).unwrap();
    let id = root["Children"][1]["AttributeViewID"].as_str().unwrap();
    assert_eq!(db.database_labels(owner, &root)[id]["name"], "任务");
    assert_eq!(db.database_labels(outsider, &root), json!({}));
    assert!(
        db.insert_database(outsider, 1, 0, existing(ins.file, 1, &ins.view))
            .is_err()
    );
    assert!(
        db.database_catalog(outsider, 1)
            .unwrap()
            .databases
            .is_empty()
    );
    assert!(db.history(outsider).unwrap().is_empty());

    let exported = temp.path().join("dup");
    db.export_current(first, &exported).unwrap();
    let path = format!("storage/av/{id}.json");
    fs::create_dir_all(exported.join(BOOK).join("storage/av")).unwrap();
    fs::copy(exported.join(&path), exported.join(BOOK).join(&path)).unwrap();
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(&exported).unwrap().books[0];
    let note = db.tree(book).unwrap()[0].id;
    assert!(db.database_catalog(note, 1).unwrap().databases.is_empty());
    assert_eq!(db.database_labels(note, &root), json!({}));
    for file in db
        .resources(book)
        .unwrap()
        .into_iter()
        .filter(|f| f.path.ends_with(&path))
    {
        assert!(db.rename_database(file.id, 1, "歧义").is_err());
        assert!(
            db.insert_database(note, 1, 0, existing(file.id, 1, &ins.view))
                .is_err()
        );
    }
    assert!(db.history(note).unwrap().is_empty());
}

#[test]
fn local_database_never_enters_the_import_baseline_and_affects_sync_token() {
    let temp = tempfile::tempdir().unwrap();
    let src = temp.path().join("input");
    seed(&src);
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(&src).unwrap().books[0];
    let note = draft(&db, book);
    let before = db.preview_local_sync(book, &src).unwrap();
    assert_eq!(db.database_slot_count(note, 1).unwrap(), 2);
    assert!(!db.get(note).unwrap().structured);
    let av = db.insert_database(note, 1, 2, create()).unwrap();
    assert_eq!(db.database_slot_count(note, 2).unwrap(), 3);
    let created = db.preview_local_sync(book, &src).unwrap();
    assert_ne!(before.token, created.token);
    assert!(created.changes.is_empty());
    db.rename_database(av.file, 1, "改名").unwrap();
    let renamed = db.preview_local_sync(book, &src).unwrap();
    assert_ne!(created.token, renamed.token);
    assert!(renamed.changes.is_empty());
    let item = db.database_catalog(note, 2).unwrap().databases.remove(0);
    let path = format!("storage/av/{}.json", item.id);
    fs::create_dir_all(src.join("storage/av")).unwrap();
    fs::write(src.join(&path), br#"{"id":"unrelated"}"#).unwrap();
    let foreign = db.preview_local_sync(book, &src).unwrap();
    assert_eq!(foreign.changes.len(), 1);
    assert_eq!(foreign.changes[0].path, path);
    assert!(!foreign.changes[0].selectable);
    let snapshot = temp.path().join("snap");
    db.export_snapshot(book, &snapshot).unwrap();
    assert!(!snapshot.join(path).exists());
    assert_eq!(db.table(av.file).unwrap().name, "改名");
}
