#![cfg(target_os = "linux")]
use obobsang::{
    Draft, Store,
    book_state::Change,
    md_tree::{Destination, Manifest, Selection},
};
use std::{fs, os::unix::fs::symlink, path::Path};
use tempfile::tempdir;
fn put(root: &Path, path: &str, data: impl AsRef<[u8]>) {
    let p = root.join(path);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, data).unwrap()
}
fn to() -> Destination {
    Destination {
        book: 1,
        parent: None,
        wrap: false,
    }
}
fn all(p: &Manifest) -> Selection {
    Selection {
        token: p.token.clone(),
        files: (0..p.files.len()).collect(),
    }
}
fn example(root: &Path) {
    put(
        root,
        "Guide.md",
        "---\ntitle: 文档\n---\n\n[章节](Guide/Part.markdown) · [[Guide/Part#Title here|标题]]\n\n![图](files/pic%201.png?size=sm#demo)\n\n[手册](files/notes.pdf)\n\n[站点](https://example.invalid)\n",
    );
    put(
        root,
        "Guide/Part.markdown",
        "# Title here\n\n[上页](../Guide.md) [资料](../files/notes.pdf)\n\n`[[None]]`\n\n![[pic 1.png]]",
    );
    put(root, "files/pic 1.png", b"image");
    put(root, "files/notes.pdf", b"document");
    put(root, "files/unrelated.txt", "secret");
}
#[test]
fn roundtrip_files_wiki_heading_crossrefs_and_assets() {
    let temp = tempdir().unwrap();
    let dir = temp.path().join("Example");
    example(&dir);
    let db = Store::open(":memory:").unwrap();
    let plan = db.preview_md_folder(&dir, &to()).unwrap();
    assert_eq!(plan.pages.len(), 2);
    assert_eq!(plan.pages[0].title, "文档");
    assert_eq!(plan.pages[1].depth, 1);
    assert_eq!(plan.links, 3, "{plan:?}");
    assert_eq!(plan.files.len(), 4, "{plan:?}");
    assert_eq!(plan.omitted, 0);
    let ids = db.import_md_folder(&dir, &to(), &all(&plan)).unwrap();
    let first = db.document(ids[0], 2).unwrap();
    let second = db.document(ids[1], 2).unwrap();
    assert_eq!(
        db.tree(1)
            .unwrap()
            .iter()
            .find(|e| e.id == ids[1])
            .unwrap()
            .parent,
        Some(ids[0])
    );
    assert_eq!(
        first["Children"][1]["Children"][0]["TextMarkBlockRefID"],
        second["ID"]
    );
    assert_eq!(
        first["Children"][1]["Children"][2]["TextMarkBlockRefID"],
        second["Children"][0]["ID"]
    );
    assert_eq!(
        second["Children"][1]["Children"][0]["TextMarkBlockRefID"],
        first["ID"]
    );
    assert_eq!(db.links(ids[0]).unwrap().len(), 2);
    assert!(db.markdown(ids[0]).unwrap().contains("?size=sm#demo"));
    assert!(db.preview_md_folder(&dir, &to()).is_err());
    let zip = temp.path().join("Archive.zip");
    let p = db.preview_md_export(ids[0], 2, true).unwrap();
    assert_eq!((p.pages.len(), p.links, p.files.len()), (2, 3, 4));
    db.export_md_tree(ids[0], 2, true, &all(&p), &zip).unwrap();
    assert!(db.export_md_tree(ids[0], 2, true, &all(&p), &zip).is_err());
    let out = temp.path().join("exported");
    let mut archive = zip::ZipArchive::new(fs::File::open(zip).unwrap()).unwrap();
    assert_eq!(archive.len(), 6);
    archive.extract(&out).unwrap();
    let md = fs::read_to_string(out.join("文档.md")).unwrap();
    assert!(
        md.contains("[章节](%E6%96%87%E6%A1%A3/Part.md)")
            && md.contains("Part.md#Title%20here")
            && md.contains("assets/file-0001.png?size=sm#demo"),
        "{md}"
    );
    let child = fs::read_to_string(out.join("文档/Part.md")).unwrap();
    assert!(
        child.contains("../assets/") && child.contains("../%E6%96%87%E6%A1%A3.md"),
        "{child}"
    );
    let other = Store::open(":memory:").unwrap();
    let p = other.preview_md_folder(&out, &to()).unwrap();
    assert_eq!((p.links, p.files.len()), (3, 4), "{p:?}");
    other.import_md_folder(&out, &to(), &all(&p)).unwrap();
    assert!(db.restore(ids[0], 2, 1).is_err());
    db.trash(ids[1], 2, true).unwrap();
    assert_eq!(db.restore(ids[0], 2, 1).unwrap(), 3);
    assert_eq!(
        db.get(ids[0]).unwrap().body,
        fs::read_to_string(dir.join("Guide.md")).unwrap()
    );
}
#[test]
fn no_implicit_import_or_archive_and_partial_selection() {
    let temp = tempdir().unwrap();
    let dir = temp.path().join("src");
    example(&dir);
    put(
        &dir,
        "Other/Leaf.MD",
        "[missing](missing.pdf) ![remote](https://example.invalid/pic.png) [[Guide]]",
    );
    put(&dir, ".hidden/hidden.md", "private");
    let db = Store::open(":memory:").unwrap();
    let parent = db
        .create(
            1,
            Draft {
                title: "parent".into(),
                body: "".into(),
            },
        )
        .unwrap();
    let to = Destination {
        wrap: true,
        parent: Some(parent),
        ..to()
    };
    let p = db.preview_md_folder(&dir, &to).unwrap();
    assert_eq!(p.pages.len(), 5);
    assert!(p.pages[0].synthetic);
    assert_eq!(p.omitted, 2, "{p:?}");
    let mut select = all(&p);
    select.files = vec![0];
    let ids = db.import_md_folder(&dir, &to, &select).unwrap();
    assert_eq!(
        db.tree(1)
            .unwrap()
            .iter()
            .find(|e| e.id == ids[0])
            .unwrap()
            .parent,
        Some(parent)
    );
    assert_eq!(
        ids.iter()
            .map(|&id| db.assets(id).unwrap().len())
            .sum::<usize>(),
        1
    );
    assert!(!db.markdown(ids[4]).unwrap().contains("https:"));
    let p = db.preview_md_export(ids[1], 2, false).unwrap();
    assert_eq!(p.pages.len(), 1);
    assert_eq!(p.files.len(), 1);
    assert_eq!(p.links, 0);
    let file = temp.path().join("one.zip");
    db.export_md_tree(
        ids[1],
        2,
        false,
        &Selection {
            token: p.token,
            files: vec![],
        },
        &file,
    )
    .unwrap();
    let mut archive = zip::ZipArchive::new(fs::File::open(file).unwrap()).unwrap();
    assert_eq!(archive.len(), 1);
    let mut text = String::new();
    std::io::Read::read_to_string(&mut archive.by_index(0).unwrap(), &mut text).unwrap();
    assert!(
        !text.contains("assets/") && !text.contains("siyuan://") && text.contains("章节"),
        "{text}"
    );
}
#[test]
fn preview_is_bound_to_content_parent_book_and_descendants() {
    let temp = tempdir().unwrap();
    let root = temp.path().join("source");
    example(&root);
    let db = Store::open(":memory:").unwrap();
    let old = all(&db.preview_md_folder(&root, &to()).unwrap());
    put(&root, "files/pic 1.png", "other");
    assert!(db.import_md_folder(&root, &to(), &old).is_err());
    let plan = all(&db.preview_md_folder(&root, &to()).unwrap());
    put(&root, "Guide/Part.markdown", "new");
    assert!(db.import_md_folder(&root, &to(), &plan).is_err());
    assert!(db.tree(1).unwrap().is_empty());
    let p = db.preview_md_folder(&root, &to()).unwrap();
    let bad = Selection {
        token: p.token.clone(),
        files: vec![0, 0],
    };
    assert!(db.import_md_folder(&root, &to(), &bad).is_err());
    let ids = db.import_md_folder(&root, &to(), &all(&p)).unwrap();
    let old = all(&db.preview_md_export(ids[0], 2, true).unwrap());
    db.trash(ids[1], 2, true).unwrap();
    let file = temp.path().join("stale.zip");
    assert!(db.export_md_tree(ids[0], 2, true, &old, &file).is_err());
    assert!(!file.exists());
    assert_eq!(
        db.preview_md_export(ids[0], 2, true).unwrap().pages.len(),
        1
    );
    db.add_book("other").unwrap();
    db.change_book(1, &db.book_catalog().unwrap().stamp, Change::Close)
        .unwrap();
    assert!(db.preview_md_folder(&root, &to()).is_err());
    assert!(db.preview_md_export(ids[0], 2, true).is_err());
}
#[test]
fn no_escape_links_aliases_or_duplicate_names() {
    let temp = tempdir().unwrap();
    let dir = temp.path().join("tree");
    let db = Store::open(":memory:").unwrap();
    for path in [
        "../other.txt",
        "%2e%2E/other.txt",
        "file:///etc/hosts",
        "/etc/hosts",
        "..%2Fother.txt",
        "//office/private.pdf",
        ".private/passwords.txt",
    ] {
        put(&dir, "a.md", format!("[x]({path})"));
        assert!(db.preview_md_folder(&dir, &to()).is_err(), "{path}");
    }
    put(&dir, "a.md", "abc");
    put(&dir, "A.markdown", "dup");
    assert!(db.preview_md_folder(&dir, &to()).is_err());
    let linked = temp.path().join("linked");
    symlink(&dir, &linked).unwrap();
    assert!(db.preview_md_folder(&linked, &to()).is_err());
    let other = temp.path().join("safe");
    put(&other, "b.md", "a");
    symlink(dir.join("a.md"), other.join("l.md")).unwrap();
    assert!(db.preview_md_folder(&other, &to()).is_err());
    let hard = temp.path().join("hard");
    fs::create_dir(&hard).unwrap();
    fs::hard_link(dir.join("a.md"), hard.join("file.md")).unwrap();
    assert!(db.preview_md_folder(&hard, &to()).is_err());
    assert!(db.tree(1).unwrap().is_empty());
}
