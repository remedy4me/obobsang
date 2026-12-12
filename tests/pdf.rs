#[path = "support/pdf.rs"]
mod support;
use obobsang::{Draft, Store, pdf::Edit};
use serde_json::{Value, json};
use std::{fs, path::Path};
use tempfile::tempdir;
const ANNOTATION: &str = "20251027110000-test001";
fn seed(root: &Path, raw: &str) -> (Store, i64, i64) {
    seed_with_pdf(root, raw, &support::fixture())
}
fn seed_with_pdf(root: &Path, raw: &str, pdf: &[u8]) -> (Store, i64, i64) {
    for dir in ["assets", "book/assets", "book/.siyuan"] {
        fs::create_dir_all(root.join(dir)).unwrap();
    }
    fs::write(root.join("book/.siyuan/conf.json"), r#"{"name":"Book"}"#).unwrap();
    fs::write(root.join("book/document.sy"),json!({"Type":"NodeDocument","Spec":"2","ID":"document","Children":[
        {"Type":"NodeParagraph","ID":"paragraph","Children":[{"Type":"NodeTextMark","TextMarkType":"a","TextMarkAHref":"assets/x.pdf","TextMarkTextContent":"View"}]}
    ]}).to_string()).unwrap();
    for dir in ["book/assets", "assets"] {
        fs::write(root.join(dir).join("x.pdf"), pdf).unwrap()
    }
    fs::write(root.join("book/assets/x.pdf.sya"), raw).unwrap();
    fs::write(root.join("assets/x.pdf.sya"), "{}").unwrap();
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(root).unwrap().books[0];
    let note = db.tree(book).unwrap()[0].id;
    let files = db.assets(note).unwrap();
    let mut pdfs = files.iter().filter(|a| a.path == "assets/x.pdf");
    let asset = pdfs.next().unwrap().id;
    assert!(db.pdf_input(note, 1, pdfs.next().unwrap().id).is_err());
    (db, note, asset)
}
fn add(note: Option<String>) -> Edit {
    Edit::Add {
        page: 2,
        rects: vec![[0.5, 0.1, 0.75, 0.4]],
        text: "Rust <书> & 文".into(),
        area: false,
        color: 2,
        note,
    }
}
fn requires_tools() -> bool {
    ["pdfinfo", "pdftoppm", "pdftotext", "prlimit"]
        .iter()
        .all(|s| Path::new("/usr/bin").join(s).is_file())
}

#[test]
fn imported_overlay_rotated_pages_conflicts_citations_and_originals() {
    if !requires_tools() {
        return;
    }
    let tmp = tempdir().unwrap();
    let raw=json!({(ANNOTATION):{"pages":[{"index":0,"positions":[[60.,310.,130.,290.]]},{"index":1,"positions":[[60.,310.,130.,290.]]}],"content":"A &lt; B","mode":"text","type":"text","color":"var(--b3-pdf-background3)","ids":["x"],"future":{"retain":true}}}).to_string();
    let (db, id, asset) = seed(&tmp.path().join("data"), &raw);
    let input = db.pdf_input(id, 1, asset).unwrap();
    let first = input.render(2, Some(ANNOTATION)).unwrap();
    assert_eq!((first.page, first.count), (1, 2));
    assert_eq!(first.image.words[0].text, "Rust");
    assert!(first.image.png.starts_with("iVBOR"));
    let a = &first.annotations[0];
    assert_eq!(a.content, "A < B");
    assert_eq!(a.pages, [1, 2]);
    assert_eq!(a.color, 3);
    assert_eq!(a.rects[0][0], 0.1);
    assert_eq!(a.rects[0][1], 0.25);
    let second = input.render(2, None).unwrap();
    assert_eq!(second.image.rotation, 90);
    assert_eq!(second.image.words[0].text, "Rotated");
    assert_eq!(second.annotations[0].rects[0][1], 0.1);
    assert!(input.render(3, None).is_err());
    let version = &first.version;
    let bad = input
        .prepare(version, add(Some("a".repeat(17_000))))
        .unwrap();
    assert!(db.pdf_commit(bad).is_err());
    let stale = db
        .pdf_input(id, 1, asset)
        .unwrap()
        .prepare(
            version,
            Edit::Remove {
                annotation: ANNOTATION.into(),
            },
        )
        .unwrap();
    let ok = db
        .pdf_input(id, 1, asset)
        .unwrap()
        .prepare(version, add(None))
        .unwrap();
    let saved = db.pdf_commit(ok).unwrap();
    assert!(saved.revision.is_none());
    assert!(db.pdf_commit(stale).is_err());
    let updated = db.pdf_input(id, 1, asset).unwrap();
    let fresh = updated.render(1, Some(&saved.annotation)).unwrap();
    assert_eq!(fresh.page, 2);
    assert_eq!(fresh.annotations.len(), 2);
    assert_eq!(fresh.annotations[1].rects[0], [0.5, 0.1, 0.75, 0.4]);
    assert_ne!(fresh.version, *version);
    let citation = updated
        .prepare(
            &fresh.version,
            Edit::Cite {
                annotation: saved.annotation.clone(),
                note: "备注".into(),
            },
        )
        .unwrap();
    assert_eq!(db.pdf_commit(citation).unwrap().revision, Some(2));
    let doc = db.document(id, 2).unwrap();
    let block = &doc["Children"][1]["Children"];
    assert_eq!(
        block[0]["TextMarkFileAnnotationRefID"],
        format!("assets/x.pdf/{}", saved.annotation)
    );
    assert_eq!(block[1]["Data"], "　备注");
    assert!(db.pdf_input(id, 1, asset).is_err());
    let book = db.get(id).unwrap().book;
    let snapshot = tmp.path().join("snapshot");
    let current = tmp.path().join("current");
    db.export_snapshot(book, &snapshot).unwrap();
    db.export_current(book, &current).unwrap();
    let path = "book/assets/x.pdf.sya";
    assert_eq!(fs::read_to_string(snapshot.join(path)).unwrap(), raw);
    assert_eq!(
        fs::read_to_string(current.join("assets/x.pdf.sya")).unwrap(),
        "{}"
    );
    let overlay: Value = serde_json::from_slice(&fs::read(current.join(path)).unwrap()).unwrap();
    assert_eq!(
        overlay[ANNOTATION],
        serde_json::from_str::<Value>(&raw).unwrap()[ANNOTATION]
    );
    assert_eq!(
        overlay[&saved.annotation]["pages"][0]["positions"][0],
        json!([60.0, 220.0, 150.0, 310.0])
    );
    assert_eq!(
        overlay[&saved.annotation]["content"],
        "Rust &lt;书&gt; &amp; 文"
    );
}

#[test]
fn malformed_and_duplicate_sidecars_remain_read_only() {
    if !requires_tools() {
        return;
    }
    for raw in [
        "[]".to_owned(),
        format!(
            r#"{{"{ANNOTATION}":{{}},"{ANNOTATION}":{{"pages":[{{"index":0,"positions":[[1,2,3,4]]}}]}}}}"#
        ),
    ] {
        let tmp = tempdir().unwrap();
        let (db, id, asset) = seed(tmp.path(), &raw);
        let input = db.pdf_input(id, 1, asset).unwrap();
        let first = input.render(1, None).unwrap();
        assert!(first.warning.is_some());
        assert!(input.prepare(&first.version, add(None)).is_err());
    }
}

#[test]
fn attachment_persists_after_restart_and_missing_or_invalid_input_is_refused() {
    let tmp = tempdir().unwrap();
    let path = tmp.path().join("app.sqlite");
    let db = Store::open(&path).unwrap();
    let id = db
        .create(
            1,
            Draft {
                title: "paper".into(),
                body: "note".into(),
            },
        )
        .unwrap();
    let rev = db.attach(id, 1, "test.pdf", b"not a PDF").unwrap();
    let invalid = db.assets(id).unwrap()[0].id;
    assert!(db.pdf_input(id, rev, invalid).is_err());
    if !requires_tools() {
        return;
    }
    let rev = db.attach(id, rev, "test.pdf", &support::fixture()).unwrap();
    let asset = db
        .assets(id)
        .unwrap()
        .into_iter()
        .find(|a| a.id != invalid)
        .unwrap();
    assert!(asset.id < 0);
    let input = db.pdf_input(id, rev, asset.id).unwrap();
    let page = input.render(2, None).unwrap();
    let empty = input.prepare(
        &page.version,
        Edit::Add {
            page: 1,
            text: "text".into(),
            color: 3,
            rects: vec![[0., 0., 1.1, 1.]],
            area: true,
            note: None,
        },
    );
    assert!(empty.is_err());
    let change = db
        .pdf_input(id, rev, asset.id)
        .unwrap()
        .prepare(&page.version, add(Some("cite".into())))
        .unwrap();
    let saved = db.pdf_commit(change).unwrap();
    drop(db);
    let db = Store::open(&path).unwrap();
    let input = db.pdf_input(id, saved.revision.unwrap(), asset.id).unwrap();
    let page = input.render(2, None).unwrap();
    assert_eq!(page.annotations[0].id, saved.annotation);
    let stale = db
        .pdf_input(id, saved.revision.unwrap(), asset.id)
        .unwrap()
        .prepare(&page.version, add(None))
        .unwrap();
    let other = Store::open(&path).unwrap();
    let toggle = |change| {
        other
            .change_book(1, &other.book_catalog().unwrap().stamp, change)
            .unwrap()
    };
    toggle(obobsang::book_state::Change::Close);
    assert!(db.pdf_input(id, saved.revision.unwrap(), asset.id).is_err());
    assert!(db.pdf_commit(stale).is_err());
    assert!(db.asset_bytes(asset.id).is_err());
    let output = tmp.path().join("export");
    db.export_current(1, &output).unwrap();
    let dir = fs::read_dir(&output)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let annotations = fs::read(dir.join(format!("{}.sya", asset.path))).unwrap();
    let overlay: Value = serde_json::from_slice(&annotations).unwrap();
    assert_eq!(overlay.as_object().unwrap().len(), 1);
    assert!(overlay.get(&saved.annotation).is_some());
    toggle(obobsang::book_state::Change::Open);
    assert!(db.asset_bytes(asset.id).is_ok());
    let change = input
        .prepare(
            &page.version,
            Edit::Remove {
                annotation: saved.annotation,
            },
        )
        .unwrap();
    db.pdf_commit(change).unwrap();
}

#[test]
fn read_only_v6_profile_with_no_overlay_table_can_export() {
    let tmp = tempdir().unwrap();
    let profile = tmp.path().join("old.sqlite");
    let mut store = Store::open(&profile).unwrap();
    let input = tmp.path().join("input");
    seed(&input, "{}");
    let book = store.import_workspace(&input).unwrap().books[0];
    drop(store);
    let prev = rusqlite::Connection::open(&profile).unwrap();
    prev.execute_batch("DROP TRIGGER pdf_attachment_delete; DROP TRIGGER pdf_resource_delete; DROP TABLE pdf_annotations;").unwrap();
    drop(prev);
    let db = Store::read_only(profile).unwrap();
    let id = db.tree(book).unwrap()[0].id;
    let asset = db
        .assets(id)
        .unwrap()
        .into_iter()
        .find(|a| a.path == "assets/x.pdf")
        .unwrap()
        .id;
    db.pdf_input(id, 1, asset).unwrap();
    let output = tmp.path().join("output");
    db.export_current(book, &output).unwrap();
    assert_eq!(
        fs::read(output.join("book/assets/x.pdf.sya")).unwrap(),
        b"{}"
    );
}

#[test]
fn area_selection_is_stored_in_crop_points_as_a_native_border() {
    if !requires_tools() {
        return;
    }
    let tmp = tempdir().unwrap();
    // Empty text layer on a single-page PDF. Keep byte offsets intact.
    let pdf = String::from_utf8(support::fixture())
        .unwrap()
        .replace("Rust book", "         ")
        .replace("4 0 R 6 0 R] /Count 2", "4 0 R      ] /Count 1");
    let (db, id, asset) = seed_with_pdf(&tmp.path().join("data"), "{}", pdf.as_bytes());
    let input = db.pdf_input(id, 1, asset).unwrap();
    let page = input.render(1, None).unwrap();
    assert_eq!(page.count, 1);
    assert!(page.image.words.is_empty());
    let change = input
        .prepare(
            &page.version,
            Edit::Add {
                page: 1,
                text: "框选".into(),
                color: 7,
                rects: vec![[0.1, 0.25, 0.5, 0.75]],
                area: true,
                note: None,
            },
        )
        .unwrap();
    let saved = db.pdf_commit(change).unwrap();
    let out = tmp.path().join("current");
    db.export_current(db.get(id).unwrap().book, &out).unwrap();
    let raw: Value =
        serde_json::from_slice(&fs::read(out.join("book/assets/x.pdf.sya")).unwrap()).unwrap();
    let anno = &raw[&saved.annotation];
    assert_eq!(anno["mode"], "rect");
    assert_eq!(anno["type"], "border");
    assert_eq!(
        anno["pages"][0]["positions"][0],
        json!([60., 310., 180., 130.])
    );
}

#[test]
fn markdown_keeps_safe_pdf_annotation_links_and_escapes_their_labels() {
    let mut db = Store::open(":memory:").unwrap();
    let dest = format!("assets/sub/A (1).PDF/{ANNOTATION}?box=20261027110000-box0001&x=1");
    let mut nodes = vec![json!({"Type":"NodeFileAnnotationRef","Children":[
        {"Type":"NodeFileAnnotationRefID","Data":dest},{"Type":"NodeFileAnnotationRefText","Data":"old"}]})];
    for path in [
        dest,
        format!("assets/%2e./paper.pdf/{ANNOTATION}"),
        "javascript:bad".into(),
    ] {
        nodes.push(json!({"Type":"NodeTextMark","TextMarkType":"file-annotation-ref","TextMarkFileAnnotationRefID":path,"TextMarkTextContent":"[new] &amp;"}));
    }
    let raw=json!({"Type":"NodeDocument","Spec":"2","ID":"20261027110000-docp001","Children":[{"Type":"NodeParagraph","Children":nodes}]}).to_string();
    let id = db.import(1, vec![raw]).unwrap()[0];
    let md = db.markdown(id).unwrap();
    let escaped =
        format!("assets/sub/A%20%281%29.PDF/{ANNOTATION}?box=20261027110000-box0001&amp;x=1");
    assert!(md.contains(&format!("[old]({escaped})")), "{md}");
    assert!(md.contains(&format!(r"[\[new\] &amp;]({escaped})")), "{md}");
    assert!(!md.contains("javascript:") && !md.contains("%2e"));
}
