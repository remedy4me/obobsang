//! Standalone structural sync round-trip for tests/local_sync_moves_compat.py.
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
    use obobsang::local_sync::Action;
    let folder = PathBuf::from(
        std::env::args_os()
            .nth(1)
            .ok_or("temporary folder required")?,
    );
    fs::create_dir(&folder)?;
    let source = folder.join("source");
    let data = source.join("data");
    fs::create_dir(&source)?;
    let mut writer = Store::open(":memory:")?;
    let root = create(&mut writer, "旧父文档", "普通更新完成", None)?;
    let old = create(&mut writer, "已有文档", "冲突采用源版本", None)?;
    let middle = create(&mut writer, "移动前", "新增一级内容", None)?;
    let end = create(&mut writer, "新增孙文档", "新增二级内容", Some(middle))?;
    let removed = create(&mut writer, "待回收", "即将回收", None)?;
    let parent = identity(&writer, root)?;
    let existing = identity(&writer, old)?;
    let child = identity(&writer, middle)?;
    let leaf = identity(&writer, end)?;
    let gone = identity(&writer, removed)?;
    writer.edit(root, 1, vec![reference(&leaf, "新增目标")])?;
    writer.edit(
        end,
        writer.get(end)?.revision,
        vec![reference(&existing, "原有目标")],
    )?;
    publish(&writer, &data)?;
    let profile = folder.join("profile.sqlite");
    let mut db = Store::open(&profile)?;
    let book = db.import_workspace(&source)?.books[0];
    fs::rename(&data, source.join("initial"))?;
    for (id, title) in [(root, "同步父文档"), (middle, "新增子文档")] {
        let current = writer.get(id)?;
        writer.save(
            id,
            current.revision,
            Draft {
                title: title.into(),
                body: current.body,
            },
        )?;
    }
    writer.move_note(middle, writer.get(middle)?.revision, Some(root), 1)?;
    writer.trash(removed, 1, true)?;
    publish(&writer, &data)?;
    let p = db.preview_local_sync(book, &source)?;
    let select = |node: &Value, action| -> Choice {
        let file = format!("{}.sy", node["doc"].as_str().unwrap());
        let change = p
            .changes
            .iter()
            .find(|c| Path::new(&c.path).ends_with(&file))
            .unwrap();
        assert!(change.selectable, "{change:?}");
        Choice {
            path: change.path.clone(),
            action,
        }
    };
    let selected = vec![
        select(&parent, Action::Update),
        select(&child, Action::Move),
        select(&gone, Action::Recycle),
    ];
    assert_eq!(
        db.apply_sync_selection(book, &source, &p.token, selected)?
            .len(),
        3
    );
    drop(db);
    let db = Store::open(&profile)?;
    assert_eq!(db.preview_local_sync(book, &source)?.unchanged, 4);
    assert_eq!(db.list(Some(book), true, "", 0)?.len(), 1);
    publish(&writer, &folder.join("expected"))?;
    db.export_snapshot(book, &folder.join("snapshot"))?;
    fs::create_dir(folder.join("workspace"))?;
    db.export_current(book, &folder.join("workspace/data"))?;
    println!(
        "{}",
        json!({"parent":parent,"existing":existing,"child":child,"leaf":leaf,"gone":gone})
    );
    Ok(())
}
