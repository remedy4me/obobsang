#[path = "../src/renderer/workspace_store.rs"]
mod store;
use obobsang::Store;
use std::{fs, path::Path};
use store::Workspaces;

fn start(root: &Path) -> Workspaces {
    let profiles = Workspaces::open(root, false).unwrap();
    Store::open(profiles.dir().join("notes.sqlite"))
        .unwrap()
        .renderer_prepare()
        .unwrap();
    profiles
}
fn empty(p: &Workspaces, name: &str) -> String {
    p.create(name, false, || panic!()).unwrap()["id"]
        .as_str()
        .unwrap()
        .into()
}
#[test]
fn two_stage_switch_and_cli_root_isolation() {
    let base = tempfile::tempdir().unwrap();
    let root = base.path().join("app");
    let p = start(&root);
    assert_eq!(p.dir(), root);
    assert!(Workspaces::open(&root, false).is_err());
    let id = empty(&p, "第二个");
    assert!(p.select("default").is_err());
    p.select(&id).unwrap();
    assert!(p.select(&id).is_err());
    assert!(p.create("其他", false, || unreachable!()).is_err());
    assert!(!p.finish(false).unwrap());
    drop(p);
    let p = start(&root);
    assert_eq!(p.dir(), root);
    p.select(&id).unwrap();
    assert!(p.finish(true).unwrap());
    assert!(p.finish(true).is_err());
    drop(p);
    let p = Workspaces::open(&root, true).unwrap();
    assert_eq!(p.dir(), root);
    assert_eq!(p.list().unwrap()["restart"], false);
    drop(p);
    let p = start(&root);
    assert_eq!(p.list().unwrap()["current"], id);
    assert_ne!(p.dir(), root);
    assert!(Workspaces::open(p.dir(), false).is_err());
    let other = start(&base.path().join("test"));
    assert!(other.select(&id).is_err());
    p.select("default").unwrap();
    assert!(p.finish(true).unwrap());
    drop(p);
    assert_eq!(start(&root).dir(), root);
}
#[test]
fn real_import_is_a_copy_and_never_exposes_paths() {
    let base = tempfile::tempdir().unwrap();
    let root = base.path().join("app");
    let p = start(&root);
    let source = base.path().join("secret");
    let book = source.join("data/20251229084023-rendert");
    fs::create_dir_all(book.join(".siyuan")).unwrap();
    let conf = book.join(".siyuan/conf.json");
    fs::write(&conf, r#"{"name":"旧资料","unknown":1}"#).unwrap();
    let before = fs::read(&conf).unwrap();
    let result = p.create("副本", true, || Ok(Some(source.clone()))).unwrap();
    assert_eq!(result["books"], 1);
    assert_eq!(fs::read(&conf).unwrap(), before);
    assert!(!result.to_string().contains("secret"));
    assert!(!p.list().unwrap().to_string().contains("secret"));
    let id = result["id"].as_str().unwrap();
    p.select(id).unwrap();
    assert!(p.finish(true).unwrap());
    drop(p);
    fs::rename(&source, base.path().join("moved")).unwrap();
    let p = start(&root);
    let db = Store::open(p.dir().join("notes.sqlite")).unwrap();
    db.renderer_prepare().unwrap();
    let res = db
        .renderer_tree("/api/notebook/lsNotebooks", &serde_json::json!({}), true)
        .unwrap();
    assert_eq!(res["data"]["notebooks"][0]["name"], "旧资料");
    drop(db);
    drop(p);
    let cli = Workspaces::open(&root, true).unwrap();
    assert_eq!(cli.dir(), root);
    cli.select(id).unwrap();
    assert!(!cli.finish(true).unwrap());
}
#[test]
fn cancellation_unsafe_inputs_and_failed_import_leave_no_entry() {
    let base = tempfile::tempdir().unwrap();
    let root = base.path().join("app");
    let p = start(&root);
    for bad in [
        "",
        ".",
        "..",
        "a/b",
        "a\\b",
        "工作空间",
        " 1",
        "<b>",
        "a\n",
        &"x".repeat(65),
    ] {
        assert!(p.create(bad, true, || panic!()).is_err());
        assert!(p.select(bad).is_err());
    }
    assert!(
        p.create("新本", true, || {
            assert!(p.finish(true).is_err());
            Ok(None)
        })
        .unwrap()
        .is_null()
    );
    let empty_dir = base.path().join("empty");
    fs::create_dir(&empty_dir).unwrap();
    for dir in [empty_dir, root.clone(), base.path().into()] {
        assert!(p.create("新本", true, || Ok(Some(dir))).is_err());
    }
    assert_eq!(
        fs::read_dir(root.join(".renderer-profiles"))
            .unwrap()
            .count(),
        0
    );
    assert_eq!(p.list().unwrap()["entries"].as_array().unwrap().len(), 1);
}
#[test]
fn missing_profile_and_conflicting_catalog_do_not_get_overwritten() {
    let base = tempfile::tempdir().unwrap();
    let root = base.path();
    let p = start(root);
    let id = empty(&p, "本");
    p.select(&id).unwrap();
    assert!(p.finish(true).unwrap());
    drop(p);
    let folder = root.join(".renderer-profiles");
    let file = folder.join(&id).join("notes.sqlite");
    fs::rename(&file, folder.join("preserved")).unwrap();
    let p = start(root);
    assert_eq!(p.list().unwrap()["recovery"], true);
    assert!(p.select(&id).is_err());
    assert!(!file.exists());
    fs::rename(folder.join("preserved"), &file).unwrap();
    p.select(&id).unwrap();
    let path = folder.join("index.json");
    fs::write(&path, b"changed").unwrap();
    assert!(p.finish(true).is_err());
    assert_eq!(fs::read(&path).unwrap(), b"changed");
    drop(p);
    assert!(Workspaces::open(root, false).is_err());
}
#[cfg(unix)]
#[test]
fn refuses_symlinked_source_profile_and_catalog() {
    use std::os::unix::fs::symlink;
    let base = tempfile::tempdir().unwrap();
    let root = base.path().join("app");
    let p = start(&root);
    let outside = base.path().join("outside");
    fs::create_dir(&outside).unwrap();
    let source = base.path().join("source");
    symlink(&outside, &source).unwrap();
    assert!(p.create("副本", true, || Ok(Some(source))).is_err());
    let id = empty(&p, "本");
    let folder = root.join(".renderer-profiles");
    fs::rename(folder.join(&id), folder.join("old")).unwrap();
    symlink(&outside, folder.join(&id)).unwrap();
    assert!(p.select(&id).is_err());
    assert_eq!(fs::read_dir(&outside).unwrap().count(), 0);
    drop(p);
    fs::rename(folder.join("index.json"), outside.join("list")).unwrap();
    symlink(outside.join("list"), folder.join("index.json")).unwrap();
    assert!(Workspaces::open(&root, false).is_err());
}

#[test]
fn forged_path_requests_fail_deserialization() {
    use serde_json::{from_value, json};
    use store::Request;
    for request in [
        json!({"action":"list","path":"/tmp"}),
        json!({"action":"import","name":"笔记","path":"../../data"}),
        json!({"action":"create","name":"笔记","dir":"../../target"}),
        json!({"action":"switch","id":"default","source":"/etc"}),
        json!({"action":"backup","path":"../../target"}),
        json!({"action":"export","path":"../../target"}),
        json!({"action":"remove"}),
        json!({"action":"import"}),
    ] {
        assert!(from_value::<Request>(request).is_err());
    }
    for request in [
        json!({"action":"list"}),
        json!({"action":"create","name":"笔记"}),
        json!({"action":"import","name":"笔记"}),
        json!({"action":"switch","id":"default"}),
        json!({"action":"backup"}),
        json!({"action":"export"}),
    ] {
        match from_value::<Request>(request).unwrap() {
            Request::List {} | Request::Backup {} | Request::Export {} => {}
            Request::Create { name } | Request::Import { name } => assert_eq!(name, "笔记"),
            Request::Switch { id } => assert_eq!(id, "default"),
        }
    }
}

#[cfg(target_os = "linux")]
#[test]
fn backup_excludes_concurrent_workspace_selection() {
    let base = tempfile::tempdir().unwrap();
    let p = start(base.path());
    let id = empty(&p, "另一本");
    p.while_idle(|| {
        assert!(p.select(&id).is_err());
        Ok(())
    })
    .unwrap();
    p.select(&id).unwrap();
    assert!(p.while_idle::<()>(|| unreachable!()).is_err());
    assert!(!p.finish(false).unwrap());
    assert_eq!(p.while_idle(|| Ok(())), Ok(()));
}

#[test]
fn damage_during_save_aborts_switch() {
    let base = tempfile::tempdir().unwrap();
    let p = start(base.path());
    let id = empty(&p, "文档");
    p.select(&id).unwrap();
    let file = base
        .path()
        .join(".renderer-profiles")
        .join(&id)
        .join("notes.sqlite");
    fs::write(&file, b"damaged").unwrap();
    assert!(p.finish(true).is_err());
    assert!(p.select(&id).is_err());
    drop(p);
    let p = start(base.path());
    assert_eq!(p.list().unwrap()["current"], "default");
    assert_eq!(p.list().unwrap()["recovery"], false);
    assert_eq!(fs::read(file).unwrap(), b"damaged");
}
