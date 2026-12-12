use obobsang::{
    Store,
    spaces::{Space, Target, parse},
};
use std::{
    ffi::OsString,
    fs,
    path::Path,
    sync::{Arc, Barrier},
};
use tempfile::tempdir;

fn args(input: &[&str]) -> Vec<OsString> {
    input.iter().map(OsString::from).collect()
}

#[test]
fn native_option_forms_keep_plus_percent_equals_and_link_arguments() {
    let root = std::env::temp_dir().join("思源 # A=+% B");
    let path = root.to_str().unwrap();
    let option = format!("--workspace={path}");
    let url = "siyuan://blocks/20261027093231-id00001";
    for raw in [
        &["--workspace", path, "--open", url][..],
        &["--open", url, &option][..],
        &["--open", &option, url][..],
    ] {
        let (target, rest) = parse(args(raw)).unwrap();
        assert_eq!(target, Target::Source(root.clone()));
        assert_eq!(rest, args(&["--open", url]));
    }
    let (target, rest) = parse(args(&["--open", path])).unwrap();
    assert_eq!(target, Target::Default);
    assert_eq!(rest, args(&["--open", path]));
    assert_eq!(
        parse(args(&["--space-id", "default"])).unwrap().0,
        Target::Default
    );
}

#[test]
fn malformed_workspace_arguments_do_not_fall_back_to_default() {
    let root = std::env::temp_dir().join("src");
    let path = root.to_str().unwrap();
    let malformed = format!("--workspace={path}\nfoo");
    for bad in [
        vec!["--workspace"],
        vec!["--workspace="],
        vec!["--workspace", ".", "--open"],
        vec!["--workspace", "relative/path"],
        vec!["--workspace", "--open", path],
        vec!["--workspace", path, "--workspace", path],
        vec!["--workspace", path, "--space-id=default"],
        vec!["--space-id=.."],
        vec!["--space-id=1234"],
        vec!["--space-id"],
        vec![&malformed],
    ] {
        assert!(parse(args(&bad)).is_err(), "{bad:?}")
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStringExt;
        assert!(parse([OsString::from_vec(b"--workspace=/tmp/invalid\xff".to_vec())]).is_err());
    }
}

fn seed(root: &Path) {
    let folder = root.join("data/20261207001236-book001/.siyuan");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("conf.json"), r#"{"name":"只读源"}"#).unwrap();
}

#[test]
fn selection_has_no_import_side_effects_and_default_store_is_preserved() {
    let tmp = tempdir().unwrap();
    let base = tmp.path().join("main");
    let source = tmp.path().join("源=目录");
    seed(&source);
    let original = source.join("data/20261207001236-book001/.siyuan/conf.json");
    let main = Space::select(&base, Target::Default).unwrap();
    let first = Store::open(main.directory().join("notes.sqlite")).unwrap();
    first.add_book("本地内容").unwrap();
    let linked = main.open(Target::Source(source.clone())).unwrap();
    let other = main.open(Target::Source(source.join("data"))).unwrap();
    assert_eq!(linked.directory(), other.directory());
    assert_eq!(linked.current.name, "源=目录");
    assert_ne!(linked.current.id, main.current.id);
    assert_eq!(
        parse([linked.argument()]).unwrap().0,
        Target::Source(source.join("data").canonicalize().unwrap())
    );
    let mut copy = Store::open(linked.directory().join("notes.sqlite")).unwrap();
    assert!(
        copy.books()
            .unwrap()
            .iter()
            .all(|book| book.name != "本地内容" && book.name != "只读源")
    );
    let offer = linked.context(&copy).unwrap().offer.unwrap();
    assert_eq!(offer, source.join("data").canonicalize().unwrap());
    copy.import_workspace(&offer).unwrap();
    assert!(linked.context(&copy).unwrap().offer.is_none());
    assert!(
        copy.books()
            .unwrap()
            .iter()
            .any(|book| book.name == "只读源")
    );
    assert!(main.context(&first).unwrap().offer.is_none());
    assert_ne!(
        main.context(&first).unwrap().channel,
        linked.context(&copy).unwrap().channel
    );
    assert!(
        first
            .books()
            .unwrap()
            .iter()
            .all(|book| book.name != "只读源")
    );
    assert_eq!(
        fs::read_to_string(original).unwrap(),
        r#"{"name":"只读源"}"#
    );
    assert_eq!(fs::read_dir(&source).unwrap().count(), 1);
    assert_eq!(fs::read_dir(source.join("data")).unwrap().count(), 1);
    let marker = fs::read_to_string(linked.directory().join("space.json")).unwrap();
    assert!(!marker.contains(tmp.path().to_str().unwrap()));
    drop(copy);
    fs::rename(&source, tmp.path().join("moved")).unwrap();
    let offline = main
        .open(Target::Existing(linked.current.id.clone()))
        .unwrap();
    assert_eq!(offline.directory(), linked.directory());
    let copy = Store::open(offline.directory().join("notes.sqlite")).unwrap();
    assert!(offline.context(&copy).unwrap().offer.is_none());
    assert!(
        copy.books()
            .unwrap()
            .iter()
            .any(|book| book.name == "只读源")
    );
    assert!(main.open(Target::Source(source)).is_err());
}

#[test]
fn independent_named_spaces_and_ambiguous_labels_do_not_alias() {
    let tmp = tempdir().unwrap();
    let main = Space::select(tmp.path(), Target::Default).unwrap();
    for bad in ["", "   ", "\nhi", "x\u{7f}y", &"文".repeat(129)] {
        assert!(main.create(bad).is_err())
    }
    let a = main.create(" 项目 / A ").unwrap();
    let b = main.create("项目 / A").unwrap();
    assert_eq!(a.name, b.name);
    assert_ne!(a.id, b.id);
    let item = main.open(Target::Existing(a.id.clone())).unwrap();
    assert_eq!(item.current, a);
    assert!(
        item.directory()
            .starts_with(tmp.path().canonicalize().unwrap().join("spaces"))
    );
    assert!(item.open(Target::Existing(a.id.clone())).is_err());
    assert_eq!(
        item.open(Target::Existing("default".into()))
            .unwrap()
            .directory(),
        main.directory()
    );
    assert_eq!(parse([item.argument()]).unwrap().0, Target::Existing(a.id));
    assert_eq!(main.catalog().unwrap().items.len(), 3);
    assert_eq!(main.catalog().unwrap().unreadable, 0);
    assert!(!tmp.path().join("项目").exists());
    assert!(main.open(Target::Existing("../secrets".into())).is_err());
}

#[test]
fn source_registration_is_atomic_during_a_launch_race() {
    let tmp = tempdir().unwrap();
    let base = tmp.path().join("data-local");
    let source = tmp.path().join("source");
    seed(&source);
    let barrier = Arc::new(Barrier::new(8));
    let handles: Vec<_> = (0..8)
        .map(|_| {
            let b = barrier.clone();
            let base = base.clone();
            let source = source.clone();
            std::thread::spawn(move || {
                b.wait();
                Space::select(&base, Target::Source(source))
                    .unwrap()
                    .directory()
            })
        })
        .collect();
    let paths: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
    assert!(paths.iter().all(|v| v == &paths[0]));
    let catalog = Space::select(&base, Target::Default)
        .unwrap()
        .catalog()
        .unwrap();
    assert_eq!(catalog.items.len(), 2);
    assert_eq!(catalog.unreadable, 0);
    assert_eq!(fs::read_dir(base.join("spaces")).unwrap().count(), 1);
}

#[test]
fn refusing_overlap_happens_before_any_new_directory_or_marker() {
    let tmp = tempdir().unwrap();
    let root = tmp.path().join("source");
    seed(&root);
    let nested = root.join("new/fresh");
    assert!(Space::select(&nested, Target::Source(root.clone())).is_err());
    assert!(!nested.parent().unwrap().exists());
    assert!(Space::select(&root, Target::Source(root.join("data"))).is_err());
    assert!(!root.join("spaces").exists());
    let base = tmp.path().join("local");
    assert!(Space::select(&base, Target::Source(root.join("gone"))).is_err());
    assert!(!base.exists());
}

#[test]
fn corrupt_entries_are_skipped_and_never_claimed_or_overwritten() {
    let tmp = tempdir().unwrap();
    let source = tmp.path().join("source");
    seed(&source);
    let main = Space::select(&tmp.path().join("main"), Target::Default).unwrap();
    let linked = main.open(Target::Source(source.clone())).unwrap();
    let marker = linked.directory().join("space.json");
    let good = fs::read(&marker).unwrap();
    fs::write(&marker, r#"{"id":"default","name":"bad","linked":false}"#).unwrap();
    assert!(
        main.open(Target::Existing(linked.current.id.clone()))
            .is_err()
    );
    assert!(main.open(Target::Source(source.clone())).is_err());
    assert!(fs::read_to_string(&marker).unwrap().contains("bad"));
    assert_eq!(main.catalog().unwrap().unreadable, 1);
    assert_eq!(main.catalog().unwrap().items.len(), 1);
    fs::write(marker, good).unwrap();
    assert_eq!(main.catalog().unwrap().items.len(), 2);
}

#[cfg(unix)]
#[test]
fn symlinks_do_not_redirect_storage() {
    use std::os::unix::fs::symlink;
    let tmp = tempdir().unwrap();
    let source = tmp.path().join("source");
    seed(&source);
    let main = Space::select(&tmp.path().join("main"), Target::Default).unwrap();
    let linked = main.open(Target::Source(source.clone())).unwrap();
    let target = source.join("notes.sqlite");
    symlink(&target, linked.directory().join("notes.sqlite")).unwrap();
    assert!(main.open(Target::Source(source.clone())).is_err());
    assert!(!target.exists());
    let original = source.join("data/20261207001236-book001/.siyuan/conf.json");
    let other = main.create("硬链接").unwrap();
    let other = main.open(Target::Existing(other.id)).unwrap();
    fs::hard_link(original, other.directory().join("notes.sqlite")).unwrap();
    assert!(main.open(Target::Existing(other.current.id)).is_err());
    let alias = tmp.path().join("alias");
    symlink(&source, &alias).unwrap();
    assert!(main.open(Target::Source(alias)).is_err());
    let app = Space::select(&tmp.path().join("elsewhere"), Target::Default).unwrap();
    symlink(&source, app.base().join("spaces")).unwrap();
    assert!(app.create("test").is_err());
    assert!(app.catalog().is_err());
    assert_eq!(fs::read_dir(&source).unwrap().count(), 1);
}
