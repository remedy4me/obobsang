//! A notebook created in an imported copy is never an import destination,
//! even if a folder with exactly its generated ID appears in the source.
use obobsang::{
    Draft, Store,
    local_sync::{Action, Choice},
};
use serde_json::{Value, json};
use std::{fs, path::Path};
use tempfile::{TempDir, tempdir};

const CONF: &str = "box/.siyuan/conf.json";
const ORIGINAL: &str = r#"{"name":"原本","custom":{"keep":7}}"#;

fn write(root: &Path, relative: &str, bytes: &str) {
    let file = root.join(relative);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, bytes).unwrap();
}

fn doc(dir: &Path, id: &str, body: &str) {
    let raw = json!({"Type":"NodeDocument","Spec":"2","ID":id,"Properties":{"title":id},
        "Children":[{"Type":"NodeParagraph","ID":format!("p-{id}"),"Children":[{"Type":"NodeText","Data":body}]}]});
    write(dir, &format!("{id}.sy"), &raw.to_string());
}

fn source() -> TempDir {
    let root = tempdir().unwrap();
    let data = root.path().join("data");
    write(&data, CONF, ORIGINAL);
    doc(&data.join("box"), "base", "old");
    root
}

fn config_path(db: &Store, book: i64) -> String {
    db.resources(book)
        .unwrap()
        .into_iter()
        .find(|r| r.path.ends_with("/.siyuan/conf.json"))
        .unwrap()
        .path
}

fn read_json(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

#[test]
fn local_addition_and_both_renames_invalidate_pending_updates_without_creating_missing_files() {
    for single in [false, true] {
        let root = source();
        let data = root.path().join("data");
        let dir = data.join("box");
        let path = if single { dir.as_path() } else { root.path() };
        let file = root.path().join("db.sqlite");
        let mut db = Store::open(&file).unwrap();
        let report = db.import_workspace(path).unwrap();
        let original = report.books[0];
        let base = db.tree(original).unwrap()[0].id;
        doc(&dir, "base", "new");
        let pending = db.preview_local_sync(original, path).unwrap();
        assert_eq!(pending.ready, 1);
        let added = db.add_workspace_book(report.workspace, "本地").unwrap();
        let conf = config_path(&db, added);
        assert!(db.apply_local_sync(original, path, &pending.token).is_err());

        let pending = db.preview_local_sync(original, path).unwrap();
        assert_eq!(pending.changes.len(), 1);
        assert_eq!(pending.changes[0].kind, "update");
        db.rename_book(added, "本地", "新本").unwrap();
        assert!(db.apply_local_sync(original, path, &pending.token).is_err());
        let pending = db.preview_local_sync(original, path).unwrap();
        db.rename_book(original, "原本", "本地改名").unwrap();
        assert!(db.apply_local_sync(original, path, &pending.token).is_err());
        assert_eq!(db.get(base).unwrap().revision, 1);
        drop(db);

        let mut db = Store::open(&file).unwrap();
        let pending = db.preview_local_sync(added, path).unwrap();
        assert_eq!(pending.ready, 1);
        assert!(!pending.changes.iter().any(|c| c.path == conf));
        assert!(
            pending
                .changes
                .iter()
                .any(|c| c.path == CONF && c.kind == "resource" && !c.selectable)
        );
        assert_eq!(
            db.apply_local_sync(added, path, &pending.token).unwrap(),
            [base]
        );
        assert_eq!(db.get(base).unwrap().body, "new");
        let current = root.path().join("current");
        db.export_current(original, &current).unwrap();
        assert_eq!(read_json(&current.join(&conf))["name"], "新本");
        assert_eq!(
            read_json(&current.join(CONF)),
            json!({"name":"本地改名","custom":{"keep":7}})
        );
        let snapshot = root.path().join("snapshot");
        db.export_snapshot(original, &snapshot).unwrap();
        assert!(!snapshot.join(&conf).exists());
        assert_eq!(fs::read_to_string(snapshot.join(CONF)).unwrap(), ORIGINAL);
        assert_eq!(fs::read_to_string(data.join(CONF)).unwrap(), ORIGINAL);
        assert!(!data.join(&conf).exists());
    }
}

#[test]
fn colliding_source_book_cannot_receive_pulls_or_match_a_workspace_on_its_own() {
    let root = source();
    let path = root.path();
    let data = path.join("data");
    let mut db = Store::open(":memory:").unwrap();
    let report = db.import_workspace(path).unwrap();
    let original = report.books[0];
    let local = db.add_workspace_book(report.workspace, "草稿本").unwrap();
    let draft = db
        .create(
            local,
            Draft {
                title: "草稿".into(),
                body: "保留".into(),
            },
        )
        .unwrap();
    let conf = config_path(&db, local);
    let prefix = conf.strip_suffix("/.siyuan/conf.json").unwrap();
    let incoming = format!("{prefix}/outside.sy");
    doc(&data.join("box"), "base", "new");
    let previous = db.preview_local_sync(original, path).unwrap();
    write(&data, &conf, r#"{"name":"外部本"}"#);
    doc(&data.join(prefix), "outside", "external");
    assert!(
        db.apply_local_sync(original, path, &previous.token)
            .is_err()
    );
    let p = db.preview_local_sync(original, path).unwrap();
    assert_eq!(p.ready, 1);
    assert!(
        p.changes
            .iter()
            .any(|c| c.path == incoming && c.kind == "added" && !c.selectable)
    );
    assert!(
        p.changes
            .iter()
            .any(|c| c.path == conf && c.kind == "resource" && !c.selectable)
    );
    let forged = vec![
        Choice {
            path: "box/base.sy".into(),
            action: Action::Update,
        },
        Choice {
            path: incoming,
            action: Action::Add,
        },
    ];
    assert!(
        db.apply_sync_selection(original, path, &p.token, forged)
            .is_err()
    );
    assert_eq!(
        db.get(db.tree(original).unwrap()[0].id).unwrap().body,
        "old"
    );
    assert_eq!(
        db.apply_local_sync(original, path, &p.token).unwrap().len(),
        1
    );
    assert_eq!(db.tree(local).unwrap().len(), 1);
    assert_eq!(db.get(draft).unwrap().body, "保留");
    let out = path.join("copy");
    db.export_current(local, &out).unwrap();
    assert_eq!(read_json(&out.join(&conf))["name"], "草稿本");
    assert_eq!(read_json(&data.join(&conf))["name"], "外部本");
    fs::rename(data.join("box"), path.join("backup")).unwrap();
    assert!(db.preview_local_sync(local, path).is_err());
    assert!(db.preview_local_sync(original, path).is_err());
}

#[test]
fn old_profiles_can_still_bind_the_initial_snapshot_after_local_book_changes() {
    let root = source();
    let path = root.path();
    let file = path.join("legacy.sqlite");
    let mut db = Store::open(&file).unwrap();
    let report = db.import_workspace(path).unwrap();
    let original = report.books[0];
    let local = db.add_workspace_book(report.workspace, "额外").unwrap();
    db.rename_book(original, "原本", "已改名").unwrap();
    drop(db);
    rusqlite::Connection::open(&file)
        .unwrap()
        .execute("DELETE FROM sync_roots", [])
        .unwrap();
    let mut db = Store::open(&file).unwrap();
    let preview = db.preview_local_sync(local, path).unwrap();
    assert!(preview.binding);
    assert_eq!(preview.unchanged, 1);
    write(&path.join("data"), CONF, r#"{"name":"不同"}"#);
    assert!(db.preview_local_sync(local, path).is_err());
    write(&path.join("data"), CONF, ORIGINAL);
    assert!(
        db.apply_local_sync(local, path, &preview.token)
            .unwrap()
            .is_empty()
    );
    assert!(!db.preview_local_sync(original, path).unwrap().binding);
}

#[test]
fn conflicting_name_config_is_preserved_while_actual_assets_still_block_dependent_documents() {
    let root = source();
    let path = root.path();
    let data = path.join("data");
    write(&data, "assets/file.txt", "old");
    let mut db = Store::open(":memory:").unwrap();
    let report = db.import_workspace(path).unwrap();
    let book = report.books[0];
    db.rename_book(book, "原本", "保留名称").unwrap();
    write(&data, CONF, r#"{"name":"源改名","custom":{"keep":9}}"#);
    doc(&data.join("box"), "base", "assets/file.txt");
    let p = db.preview_local_sync(book, path).unwrap();
    assert_eq!(p.ready, 1);
    assert!(
        p.changes
            .iter()
            .any(|c| c.path == CONF && c.kind == "resource" && c.detail.contains("冲突"))
    );
    write(&data, "assets/file.txt", "new");
    assert!(db.apply_local_sync(book, path, &p.token).is_err());
    doc(&data.join("box"), "plain", "new text");
    let p = db.preview_local_sync(book, path).unwrap();
    assert_eq!(p.ready, 0);
    assert!(
        p.changes
            .iter()
            .any(|c| c.path == "box/base.sy" && !c.selectable)
    );
    let add = Choice {
        path: "box/plain.sy".into(),
        action: Action::Add,
    };
    assert_eq!(
        db.apply_sync_selection(book, path, &p.token, vec![add])
            .unwrap()
            .len(),
        1
    );
    let out = path.join("copy");
    db.export_current(book, &out).unwrap();
    assert_eq!(
        read_json(&out.join(CONF)),
        json!({"name":"保留名称","custom":{"keep":7}})
    );
    assert_eq!(
        fs::read_to_string(out.join("assets/file.txt")).unwrap(),
        "old"
    );
    assert_eq!(read_json(&data.join(CONF))["name"], "源改名");
}

#[test]
fn document_moved_into_a_local_book_cannot_be_replaced_from_its_old_path() {
    let root = source();
    let path = root.path();
    let mut db = Store::open(":memory:").unwrap();
    let report = db.import_workspace(path).unwrap();
    let original = report.books[0];
    let note = db.tree(original).unwrap()[0].id;
    let local = db.add_workspace_book(report.workspace, "草稿本").unwrap();
    doc(&path.join("data/box"), "base", "externally updated");
    let p = db.preview_local_sync(original, path).unwrap();
    assert_eq!(p.ready, 1);
    db.move_note(note, 1, None, local).unwrap();
    assert!(db.apply_local_sync(original, path, &p.token).is_err());
    let p = db.preview_local_sync(original, path).unwrap();
    assert!(
        p.changes
            .iter()
            .any(|c| c.path == "box/base.sy" && c.kind == "conflict" && !c.selectable)
    );
    let force = Choice {
        path: "box/base.sy".into(),
        action: Action::UseSource,
    };
    assert!(
        db.apply_sync_selection(original, path, &p.token, vec![force])
            .is_err()
    );
    let current = db.get(note).unwrap();
    assert_eq!(current.book, local);
    assert_eq!(current.body, "old");
}
