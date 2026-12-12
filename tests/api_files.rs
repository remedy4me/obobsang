//! Asset API boundaries that cannot safely be compared against native path handlers.
use obobsang::{Store, book_state::Change};
use serde_json::{Value, json};
use std::{fs, path::Path};
use tempfile::{TempDir, tempdir};

const DOC: &str = "20261027110100-doc0001";
const PARA: &str = "20261027110101-para001";
const BOX: &str = "20261027110000-box0001";
const IGNORE: &str = ".siyuan/assets-cleanup-ignore";
const RULES: &str = "# 保护图片\n*.png\n!free.png\n";

fn write(root: &Path, path: &str, data: &str) {
    let dst = root.join(path);
    fs::create_dir_all(dst.parent().unwrap()).unwrap();
    fs::write(dst, data).unwrap()
}
fn source() -> TempDir {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    write(
        dir,
        &format!("{BOX}/.siyuan/conf.json"),
        r#"{"name":"Test"}"#,
    );
    let media =
        |url: &str| json!({"Type":"NodeImage","Children":[{"Type":"NodeLinkDest","Data":url}]});
    let doc = json!({"ID":DOC,"Type":"NodeDocument","Spec":"2",
    "Properties":{"title":"资产","custom-sy-template-export-name":"  彩色  ","custom-sy-template-export-directory":"计划"},
    "Children":[{"ID":PARA,"Type":"NodeParagraph","Children":[
    media("assets/img.png?v=2"),media("assets/lost.png"),media("file:///private/root.png"),
    media("assets/%2e%2e/hidden"),media("javascript:alert(1)"),
    {"Type":"NodeTextMark","TextMarkType":"a","TextMarkAHref":"assets/report.pdf"},
    {"Type":"NodeInlineHTML","Data":"<script>const s='<img src=\"assets/ignored.png\">';</script><img src=\"assets/img.png\">"}
    ]}]});
    write(dir, &format!("{BOX}/{DOC}.sy"), &doc.to_string());
    for name in ["img.png", "keep.png", "free.png", "report.pdf", ".internal"] {
        write(dir, &format!("assets/{name}"), "raw")
    }
    write(dir, "assets/report.pdf.sya", "{}");
    write(dir, "templates/plan.md", "{{never_execute}}");
    write(dir, IGNORE, RULES);
    tmp
}
fn data(store: &Store, path: &str, body: Value) -> Value {
    let v = store.api(&format!("/api/{path}"), &body);
    assert_eq!(v["code"], 0, "{path}: {v}");
    v["data"].clone()
}
fn denied(store: &Store, path: &str, body: Value) {
    let v = store.api(&format!("/api/{path}"), &body);
    assert_ne!(v["code"], 0, "{path}: {v}");
    assert!(v["data"].is_null(), "{path}: {v}")
}

#[test]
fn queries_only_read_imported_bytes_and_export_rules_losslessly() {
    let dir = source();
    let tmp = tempdir().unwrap();
    let db = tmp.path().join("store");
    let mut writer = Store::open(&db).unwrap();
    let book = writer.import_workspace(dir.path()).unwrap().books[0];
    assert_eq!(
        writer
            .preview_local_sync(book, dir.path())
            .unwrap()
            .changes
            .len(),
        0
    );
    let reader = Store::read_only(&db).unwrap();
    let before = data(&reader, "asset/statAsset", json!({"path":"assets/img.png"}));
    assert_eq!(before["size"], 3);
    write(dir.path(), "assets/report.pdf.sya", "EXTERNAL");
    write(dir.path(), "assets/img.png", "EXTERNAL");
    write(dir.path(), IGNORE, "EXTERNAL");
    drop(dir);
    assert_eq!(
        data(&reader, "asset/statAsset", json!({"path":"assets/img.png"})),
        before
    );
    assert_eq!(
        data(
            &reader,
            "asset/getFileAnnotation",
            json!({"path":"assets/report.pdf.sya"})
        ),
        json!({"data":"{}"})
    );
    let rules = data(&reader, "asset/getAssetCleanupIgnore", json!({}));
    assert_eq!(rules["content"], RULES);
    assert_eq!(rules["revision"].as_str().unwrap().len(), 64);
    let unused = data(&reader, "asset/getUnusedAssets", json!({"all":true}));
    assert_eq!(
        unused,
        json!([{"name":"free.png","item":"assets/free.png","path":"assets/free.png"}])
    );
    let templates = data(&reader, "search/searchTemplate", json!({"k":"plan"}));
    assert_eq!(templates["templates"][0]["path"], "templates/plan.md");
    assert!(!templates.to_string().contains("never_execute"));
    for (mode, name) in [(true, "original"), (false, "current")] {
        let dst = tmp.path().join(name);
        if mode {
            writer.export_snapshot(book, &dst).unwrap()
        } else {
            writer.export_current(book, &dst).unwrap()
        }
        assert_eq!(fs::read_to_string(dst.join(IGNORE)).unwrap(), RULES);
        assert_eq!(
            fs::read_to_string(dst.join("assets/img.png")).unwrap(),
            "raw"
        )
    }
}

#[test]
fn active_structure_only_and_unsafe_destinations_are_not_returned() {
    let dir = source();
    let mut store = Store::open(":memory:").unwrap();
    let book = store.import_workspace(dir.path()).unwrap().books[0];
    let doc = store.tree(book).unwrap()[0].id;
    assert_eq!(
        data(&store, "asset/getDocImageAssets", json!({"id":PARA})),
        json!(["assets/img.png?v=2", "assets/lost.png"])
    );
    assert_eq!(
        data(
            &store,
            "asset/getDocAssets",
            json!({"id":DOC,"retainQueryStr":false})
        ),
        json!([
            "assets/img.png",
            "assets/lost.png",
            "assets/report.pdf",
            "assets/img.png"
        ])
    );
    assert_eq!(
        data(&store, "asset/getMissingAssets", json!({})),
        json!([{"name":"lost.png","item":"assets/lost.png","blockIDs":[PARA]}])
    );
    let links = || {
        data(
            &store,
            "asset/findAssetReferences",
            json!({"path":"assets/img.png"}),
        )
    };
    assert_eq!(links()["references"][1]["type"], "html");
    assert_eq!(
        data(
            &store,
            "template/getDocSaveAsTemplateInfo",
            json!({"id":PARA})
        ),
        json!({"name":"彩色","directory":"计划","hasDatabase":false})
    );
    store.trash(doc, 1, true).unwrap();
    assert_eq!(links()["references"], json!([]));
    assert_eq!(data(&store, "asset/getMissingAssets", json!({})), json!([]));
    denied(&store, "asset/getDocAssets", json!({"id":DOC}));
}

#[test]
fn closed_partial_or_ambiguous_workspaces_never_supply_global_data() {
    let dir = source();
    write(dir.path(), "other/.siyuan/conf.json", r#"{"name":"Other"}"#);
    let tmp = tempdir().unwrap();
    let db = tmp.path().join("store");
    let mut writer = Store::open(&db).unwrap();
    let report = writer.import_workspace(dir.path()).unwrap();
    let reader = Store::read_only(&db).unwrap();
    let check = |s: &Store| {
        denied(s, "asset/statAsset", json!({"path":"assets/img.png"}));
        denied(s, "asset/getAssetCleanupIgnore", json!({}));
        denied(s, "search/searchTemplate", json!({"k":""}));
        denied(
            s,
            "asset/findAssetReferences",
            json!({"path":"assets/img.png"}),
        );
    };
    writer
        .change_book(
            report.books[1],
            &writer.book_catalog().unwrap().stamp,
            Change::Close,
        )
        .unwrap();
    check(&reader);
    writer
        .change_book(
            report.books[1],
            &writer.book_catalog().unwrap().stamp,
            Change::Open,
        )
        .unwrap();
    data(&reader, "asset/getAssetCleanupIgnore", json!({}));
    let second = tempdir().unwrap();
    write(
        second.path(),
        "distinct/.siyuan/conf.json",
        r#"{"name":"third"}"#,
    );
    writer.import_workspace(second.path()).unwrap();
    check(&reader);
    let mut single = Store::open(":memory:").unwrap();
    let b = single
        .import_workspace(&dir.path().join(BOX))
        .unwrap()
        .books[0];
    check(&single);
    assert!(
        !single
            .resources(b)
            .unwrap()
            .iter()
            .any(|r| r.path == IGNORE)
    )
}

#[test]
fn hostile_paths_do_not_grant_read_access() {
    let mut s = Store::open(":memory:").unwrap();
    s.import_workspace(source().path()).unwrap();
    for p in [
        "../secret",
        "/tmp/example",
        "assets/../secret",
        "assets/%2E%2E/test",
        "assets/hidden/.secret",
        "assets/.internal",
        "assets/test\\link",
        "assets//test",
        "file:///tmp/none",
        "https://example.invalid/probe",
        "assets/a\0.png",
    ] {
        for op in [
            "getFileAnnotation",
            "statAsset",
            "getImageOCRText",
            "findAssetReferences",
        ] {
            denied(&s, &format!("asset/{op}"), json!({"path":p}))
        }
    }
    denied(
        &s,
        "asset/getFileAnnotation",
        json!({"path":"assets/img.png"}),
    );
    denied(
        &s,
        "search/searchAsset",
        json!({"k":"","match":{"mode":"regex","value":"("}}),
    );
    assert!(
        !data(&s, "search/searchAsset", json!({"k":""}))
            .to_string()
            .contains(".internal")
    );
}

#[test]
fn legacy_snapshot_never_backfills_timestamps_from_source() {
    let dir = source();
    let tmp = tempdir().unwrap();
    let db = tmp.path().join("db");
    Store::open(&db)
        .unwrap()
        .import_workspace(dir.path())
        .unwrap();
    let sql = rusqlite::Connection::open(&db).unwrap();
    sql.execute_batch("DROP TABLE asset_times").unwrap();
    let reader = Store::read_only(&db).unwrap();
    denied(&reader, "asset/statAsset", json!({"path":"assets/img.png"}));
    denied(&reader, "search/searchAsset", json!({"k":"img"}));
    data(&reader, "asset/getDocAssets", json!({"id":DOC}));
    assert!(!sql.table_exists(None, "asset_times").unwrap());
}

#[test]
#[cfg(unix)]
fn ignore_file_symlinks_abort_import() {
    let root = source();
    let other = tempdir().unwrap();
    fs::rename(root.path().join(IGNORE), other.path().join("secret")).unwrap();
    std::os::unix::fs::symlink(other.path().join("secret"), root.path().join(IGNORE)).unwrap();
    let mut store = Store::open(":memory:").unwrap();
    assert!(store.import_workspace(root.path()).is_err());
    assert_eq!(store.books().unwrap().len(), 1);
}

#[test]
fn backups_preserve_stat_and_quarantine_is_observed_across_connections() {
    use obobsang::{assets::AssetSelection, backup};
    let dir = tempdir().unwrap();
    let db = dir.path().join("db");
    let mut writer = Store::open(&db).unwrap();
    let book = writer.import_workspace(source().path()).unwrap().books[0];
    let reader = Store::read_only(&db).unwrap();
    let stat = json!({"path":"assets/free.png"});
    let initial = data(&reader, "asset/statAsset", stat.clone());
    let file = dir.path().join("archive");
    writer.backup(&file).unwrap();
    let change = |restore| {
        let item = writer
            .asset_usage(book)
            .unwrap()
            .into_iter()
            .find(|f| f.path == "assets/free.png")
            .unwrap();
        writer
            .change_assets(
                book,
                restore,
                &[AssetSelection {
                    id: item.id,
                    token: item.token.unwrap(),
                }],
            )
            .unwrap();
    };
    change(false);
    denied(&reader, "asset/statAsset", stat.clone());
    assert_eq!(
        data(&reader, "search/searchAsset", json!({"k":"free"})),
        json!([])
    );
    let restored = dir.path().join("copy");
    backup::copy_from(&file, &restored).unwrap();
    assert_eq!(
        data(
            &Store::read_only(restored).unwrap(),
            "asset/statAsset",
            stat.clone()
        ),
        initial
    );
    change(true);
    assert_eq!(data(&reader, "asset/statAsset", stat), initial);
}

#[test]
fn missing_links_resolve_private_and_new_attachments_without_publishing_them() {
    let dir = source();
    write(
        dir.path(),
        &format!("{BOX}/{DOC}/assets/lost.png"),
        "private",
    );
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(dir.path()).unwrap().books[0];
    let note = db.tree(book).unwrap()[0].id;
    db.attach(note, 1, "local.txt", b"new").unwrap();
    assert_eq!(data(&db, "asset/getMissingAssets", json!({})), json!([]));
    denied(&db, "asset/statAsset", json!({"path":"assets/lost.png"}));
    assert_eq!(
        data(&db, "search/searchAsset", json!({"k":"lost"})),
        json!([])
    );
}
