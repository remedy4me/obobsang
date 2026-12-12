//! Prepare real .sy revisions from an independent writer, then pull selected
//! changes into a separate profile. tests/local_sync_compat.py checks both exports.
use obobsang::{Draft, Store, blocks::Edit, local_sync::Choice};
use serde_json::{Value, json};
use std::{
    error::Error,
    fs,
    path::{Path, PathBuf},
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn create(db: &mut Store, title: &str, body: &str, parent: Option<i64>) -> Result<i64> {
    let id = db.create(
        1,
        Draft {
            title: title.into(),
            body: body.into(),
        },
    )?;
    if parent.is_some() {
        db.move_note(id, 1, parent, 1)?;
    }
    Ok(id)
}

fn identity(db: &Store, id: i64) -> Result<Value> {
    let root = db.document(id, db.get(id)?.revision)?;
    Ok(json!({"doc":root["ID"], "block":root["Children"][0]["ID"]}))
}

fn text(value: &str) -> Edit {
    Edit::Text {
        path: vec![0, 0],
        text: value.into(),
    }
}

fn reference(target: &Value, label: &str) -> Edit {
    Edit::Reference {
        index: 0,
        target: target["block"].as_str().unwrap().into(),
        label: label.into(),
    }
}

fn publish(db: &Store, data: &Path) -> Result<()> {
    db.export_current(1, data)?;
    fs::create_dir(data.join("assets"))?;
    fs::write(data.join("assets/sample.bin"), [0, 255, 42, 0])?;
    Ok(())
}

fn main() -> Result<()> {
    let folder = PathBuf::from(
        std::env::args_os()
            .nth(1)
            .ok_or("expected temporary output directory")?,
    );
    fs::create_dir(&folder)?;
    let source = folder.canonicalize()?.join("source");
    fs::create_dir(&source)?;
    let data = source.join("data");
    let mut writer = Store::open(":memory:")?;
    let root = create(&mut writer, "同步父文档", "父文档初稿", None)?;
    let old = create(&mut writer, "已有文档", "冲突前的版本", None)?;
    let parent = identity(&writer, root)?;
    let existing = identity(&writer, old)?;
    publish(&writer, &data)?;

    let profile = folder.join("profile.sqlite");
    let mut db = Store::open(&profile)?;
    let book = db.import_workspace(&source)?.books[0];
    let first = db.tree(book)?[0].id;
    let find = |db: &Store, doc: &Value| -> Result<i64> {
        Ok(db
            .resolve_block(first, doc["block"].as_str().unwrap())?
            .ok_or("missing paragraph")?)
    };
    let local_parent = find(&db, &parent)?;
    let local_existing = find(&db, &existing)?;
    assert_eq!(db.preview_local_sync(book, &source)?.unchanged, 2);
    let local_revision = db.edit(local_existing, 1, vec![text("本地保留在历史中")])?;

    // Only the independent writer replaces its own disposable data directory.
    fs::rename(&data, source.join("initial"))?;
    let middle = create(&mut writer, "新增子文档", "新增一级内容", Some(root))?;
    let child = identity(&writer, middle)?;
    let end = create(&mut writer, "新增孙文档", "新增二级内容", Some(middle))?;
    let leaf = identity(&writer, end)?;
    writer.edit(
        root,
        1,
        vec![text("普通更新完成"), reference(&leaf, "新增目标")],
    )?;
    writer.edit(old, 1, vec![text("冲突采用源版本")])?;
    writer.edit(
        end,
        writer.get(end)?.revision,
        vec![reference(&existing, "原有目标")],
    )?;
    publish(&writer, &data)?;

    let preview = db.preview_local_sync(book, &source)?;
    assert_eq!(preview.changes.len(), 4);
    let change = |node: &Value| {
        let name = format!("{}.sy", node["doc"].as_str().unwrap());
        preview
            .changes
            .iter()
            .find(|c| Path::new(&c.path).ends_with(&name))
            .unwrap()
    };
    assert!(preview.changes.iter().all(|c| c.selectable));
    assert_eq!(change(&parent).kind, "update");
    assert_eq!(change(&existing).kind, "conflict");
    assert_eq!(change(&child).kind, "added");
    assert_eq!(change(&leaf).kind, "added");
    assert_eq!(change(&leaf).parent.as_ref(), Some(&change(&child).path));
    let comparison =
        db.local_sync_compare(book, &source, &preview.token, &change(&existing).path)?;
    assert_eq!(comparison.local.body, "本地保留在历史中");
    assert_eq!(comparison.incoming.body, "冲突采用源版本");

    // Try the descendant without its new parent. No other selected change
    // may be applied by this failed batch, including the conflict resolution.
    let select = |node: &Value, action: &str| {
        serde_json::from_value::<Choice>(json!({"path":change(node).path, "action":action}))
    };
    let batch = || -> Result<Vec<Choice>> {
        Ok(vec![
            select(&parent, "update")?,
            select(&existing, "use_source")?,
            select(&leaf, "add")?,
        ])
    };
    assert!(
        db.apply_sync_selection(book, &source, &preview.token, batch()?)
            .is_err()
    );
    assert_eq!(db.preview_local_sync(book, &source)?.token, preview.token);
    assert_eq!(db.tree(book)?.len(), 2);
    let mut choices = batch()?;
    choices.push(select(&child, "add")?);
    let accepted = db.apply_sync_selection(book, &source, &preview.token, choices)?;
    assert_eq!(accepted.len(), 4);
    drop(db);

    let db = Store::open(&profile)?;
    let local_child = find(&db, &child)?;
    let local_leaf = find(&db, &leaf)?;
    let tree = db.tree(book)?;
    assert_eq!(tree.len(), 4);
    for (id, parent) in [(local_child, local_parent), (local_leaf, local_child)] {
        assert_eq!(
            tree.iter().find(|n| n.id == id).unwrap().parent,
            Some(parent)
        );
    }
    for (from, to) in [(local_parent, local_leaf), (local_leaf, local_existing)] {
        assert!(
            db.links(from)?
                .iter()
                .any(|link| link.id == to && !link.incoming)
        );
    }
    assert_eq!(db.get(local_existing)?.body, "冲突采用源版本");
    assert!(
        db.history(local_existing)?
            .iter()
            .any(|v| v.revision == local_revision)
    );
    assert_eq!(db.preview_local_sync(book, &source)?.unchanged, 4);
    // A second export from the independent writer catches accidental writes
    // to the source, even if a comparison with the local state would pass.
    publish(&writer, &folder.join("expected"))?;
    db.export_snapshot(book, &folder.join("snapshot"))?;
    fs::create_dir(folder.join("workspace"))?;
    db.export_current(book, &folder.join("workspace/data"))?;
    println!(
        "{}",
        json!({"parent":parent,"existing":existing,"child":child,"leaf":leaf})
    );
    Ok(())
}
