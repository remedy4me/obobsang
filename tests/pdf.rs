#[path = "support/pdf.rs"]
mod support;
use obobsang::{
    Draft, Store,
    pdf::{Edit, Selection},
};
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
    let version = &page.version;
    let impact = db
        .pdf_impact(
            id,
            saved.revision.unwrap(),
            asset.id,
            version,
            &saved.annotation,
        )
        .unwrap();
    assert_eq!(impact.blocks, 1);
    let change = input
        .prepare(
            version,
            Edit::Remove {
                annotation: saved.annotation.clone(),
            },
        )
        .unwrap();
    assert!(db.pdf_commit(change).is_err());
    let pending = db
        .pdf_input(id, saved.revision.unwrap(), asset.id)
        .unwrap()
        .prepare(
            version,
            Edit::RemoveConfirmed {
                annotation: saved.annotation.clone(),
                token: impact.token,
            },
        )
        .unwrap();
    db.pdf_commit(pending).unwrap();
    let doc = db.document(id, saved.revision.unwrap()).unwrap();
    assert!(doc.to_string().contains(&saved.annotation));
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

fn part(page: u32) -> Selection {
    Selection {
        page,
        rects: vec![[0.1, 0.25, 0.5, 0.75]],
    }
}

#[test]
fn multi_page_text_and_area_validate_every_page_and_rollback() {
    if !requires_tools() {
        return;
    }
    let tmp = tempdir().unwrap();
    let (db, id, asset) = seed(tmp.path(), "{}");
    let input = || db.pdf_input(id, 1, asset).unwrap();
    let version = input().render(1, None).unwrap().version;
    let mark = |pages: Vec<Selection>, area, note| Edit::Mark {
        pages,
        text: "a < b & c".into(),
        area,
        border: !area,
        color: 6,
        note,
    };
    for pages in [
        vec![],
        vec![part(0)],
        vec![part(1), part(1)],
        vec![part(2), part(1)],
        vec![part(1), part(3)],
        vec![part(2), part(3)],
        vec![part(1), part(2), part(3)],
        vec![
            part(1),
            Selection {
                page: 2,
                rects: vec![[0., 0., 2., 1.]],
            },
        ],
        vec![
            Selection {
                page: 1,
                rects: vec![[0., 0., 1., 1.]; 512],
            },
            part(2),
        ],
    ] {
        assert!(input().prepare(&version, mark(pages, false, None)).is_err());
    }
    let bad = input()
        .prepare(
            &version,
            mark(vec![part(1), part(2)], false, Some("x".repeat(17000))),
        )
        .unwrap();
    assert!(db.pdf_commit(bad).is_err());
    assert!(input().render(1, None).unwrap().annotations.is_empty());
    for area in [false, true] {
        let version = input().render(1, None).unwrap().version;
        let change = input()
            .prepare(&version, mark(vec![part(1), part(2)], area, None))
            .unwrap();
        let saved = db.pdf_commit(change).unwrap();
        for page in 1..=2 {
            let result = input().render(page, None).unwrap();
            let n = result
                .annotations
                .iter()
                .find(|n| n.id == saved.annotation)
                .unwrap();
            assert_eq!(n.pages, [1, 2]);
            assert_eq!(n.content, "a < b & c");
            assert_eq!((n.border, n.area, n.color), (!area, area, 6));
            assert_eq!(n.rects, part(page).rects);
        }
    }
}
#[test]
fn partial_updates_keep_extension_fields_original_positions_and_relationships() {
    if !requires_tools() {
        return;
    }
    let tmp = tempdir().unwrap();
    let raw = r#"{"20251027110000-test001":{"pages":[{"index":0,"positions":[[60,310,180,130]],"ext":{"x":1}},{"index":1,"positions":[[60,310,180,130]],"large":123456789012345678901234}],"type":"text","mode":"rect","color":"unsafe","content":"A &amp; B\r\nC","ids":["keep"],"future":{"precise":1.12345678901234567890123}}}"#;
    let root = tmp.path().join("workspace");
    let (db, id, asset) = seed(&root, raw);
    let input = || db.pdf_input(id, 1, asset).unwrap();
    let v = input().render(1, None).unwrap().version;
    let edit = |color, region| Edit::Update {
        annotation: ANNOTATION.into(),
        text: None,
        color,
        border: Some(true),
        region,
        note: None,
    };
    assert!(input().prepare(&v, edit(Some(0), None)).is_err());
    assert!(input().prepare(&v, edit(None, Some(part(3)))).is_err());
    let pending = input().prepare(&v, edit(Some(1), None)).unwrap();
    let result = db
        .pdf_commit(input().prepare(&v, edit(Some(5), Some(part(2)))).unwrap())
        .unwrap();
    assert_eq!(result.annotation, ANNOTATION);
    assert!(db.pdf_commit(pending).is_err());
    let page = input().render(2, None).unwrap();
    assert!(page.annotations[0].border);
    assert_eq!(page.annotations[0].rects, part(2).rects);
    assert_eq!(page.annotations[0].related, 1);
    let book = db.get(id).unwrap().book;
    let out = tmp.path().join("out");
    db.export_current(book, &out).unwrap();
    let path = "book/assets/x.pdf.sya";
    let export = fs::read_to_string(out.join(path)).unwrap();
    assert!(
        export.contains("123456789012345678901234") && export.contains("1.12345678901234567890123")
    );
    let doc: Value = serde_json::from_str(&export).unwrap();
    let n = &doc[ANNOTATION];
    assert_eq!(n["color"], "var(--b3-pdf-background5)");
    assert_eq!(n["pages"][0]["positions"], json!([[60, 310, 180, 130]]));
    assert_eq!(n["pages"][0]["ext"]["x"], 1);
    assert_eq!(n["ids"], json!(["keep"]));
    assert_eq!(n["content"], "A &amp; B\r\nC");
    assert_eq!(fs::read_to_string(root.join(path)).unwrap(), raw);
    let stale = input()
        .prepare(
            &page.version,
            Edit::Update {
                annotation: ANNOTATION.into(),
                text: Some("<script> &amp;".into()),
                color: None,
                border: None,
                region: None,
                note: Some("note".into()),
            },
        )
        .unwrap();
    let updated = db.pdf_commit(stale).unwrap();
    assert_eq!(updated.revision, Some(2));
    let page = db.pdf_input(id, 2, asset).unwrap().render(2, None).unwrap();
    assert_eq!(page.annotations[0].content, "<script> &amp;");
    assert_eq!(page.annotations[0].color, 5);
}

#[test]
fn confirming_deletion_rechecks_other_notes_without_rewriting_them() {
    if !requires_tools() {
        return;
    }
    let tmp = tempdir().unwrap();
    let (mut db, id, asset) = seed(tmp.path(), "{}");
    let book = db.get(id).unwrap().book;
    let version = db
        .pdf_input(id, 1, asset)
        .unwrap()
        .render(1, None)
        .unwrap()
        .version;
    let pending = db
        .pdf_input(id, 1, asset)
        .unwrap()
        .prepare(&version, add(None))
        .unwrap();
    let key = db.pdf_commit(pending).unwrap().annotation;
    let version = db
        .pdf_input(id, 1, asset)
        .unwrap()
        .render(1, None)
        .unwrap()
        .version;
    let impact = |db: &Store| db.pdf_impact(id, 1, asset, &version, &key).unwrap();
    let remove = |db: &Store, token| {
        db.pdf_input(id, 1, asset)
            .unwrap()
            .prepare(
                &version,
                Edit::RemoveConfirmed {
                    annotation: key.clone(),
                    token,
                },
            )
            .unwrap()
    };
    let clean = impact(&db);
    assert_eq!(clean.blocks, 0);
    let staged = remove(&db, clean.token);
    let dest = format!("assets/x.pdf/{key}");
    let n = json!({"Type":"NodeTextMark","TextMarkType":"file-annotation-ref","TextMarkFileAnnotationRefID":dest,"TextMarkTextContent":"ref"});
    let reference = json!({"Type":"NodeDocument","ID":"second","Spec":"2","Properties":{"title":"Second"},"Children":[
        {"Type":"NodeParagraph","ID":"first","Children":[n,n]},
        {"Type":"NodeParagraph","ID":"second-p","Children":[{"Type":"NodeFileAnnotationRef","Children":[{"Type":"NodeFileAnnotationRefID","Data":dest},{"Type":"NodeFileAnnotationRefText","Data":"legacy"}]}]}
    ]});
    let other = db.import(book, vec![reference.to_string()]).unwrap()[0];
    assert!(db.pdf_commit(staged).is_err());
    let refs = impact(&db);
    assert_eq!(refs.blocks, 2);
    db.trash(other, 1, true).unwrap();
    let archived = impact(&db);
    assert_eq!(archived.blocks, 0);
    assert!(archived.archived > 0);
    assert!(db.pdf_commit(remove(&db, refs.token)).is_err());
    db.pdf_commit(remove(&db, archived.token)).unwrap();
    assert!(
        db.pdf_input(id, 1, asset)
            .unwrap()
            .render(1, None)
            .unwrap()
            .annotations
            .is_empty()
    );
    db.trash(other, db.get(other).unwrap().revision, false)
        .unwrap();
    assert!(
        db.document(other, db.get(other).unwrap().revision)
            .unwrap()
            .to_string()
            .contains(&dest)
    );
}
#[test]
fn legacy_thumbnail_names_are_not_replaced_by_excerpt_edits() {
    if !requires_tools() {
        return;
    }
    let tmp = tempdir().unwrap();
    let raw=json!({(ANNOTATION):{"pages":[{"index":0,"positions":[[60,310,180,130]]}],"content":format!("paper-P1-{ANNOTATION}"),"color":"var(--b3-pdf-background7)","type":"border"}}).to_string();
    let (db, id, asset) = seed(tmp.path(), &raw);
    let input = || db.pdf_input(id, 1, asset).unwrap();
    let page = input().render(1, None).unwrap();
    assert!(page.annotations[0].fixed_label && page.annotations[0].area);
    let update = |text| Edit::Update {
        annotation: ANNOTATION.into(),
        text,
        color: Some(5),
        border: Some(false),
        region: Some(part(1)),
        note: None,
    };
    assert!(
        input()
            .prepare(&page.version, update(Some("new".into())))
            .is_err()
    );
    db.pdf_commit(input().prepare(&page.version, update(None)).unwrap())
        .unwrap();
    let item = input().render(1, None).unwrap().annotations.remove(0);
    assert!(item.area && !item.border && item.fixed_label);
    assert_eq!(item.color, 5);
    assert_eq!(item.content, format!("paper-P1-{ANNOTATION}"));
}

#[test]
fn removal_respects_shadowed_files_hidden_books_and_stale_confirmation() {
    if !requires_tools() {
        return;
    }
    let tmp = tempdir().unwrap();
    let raw=json!({(ANNOTATION):{"pages":[{"index":0,"positions":[[60,310,180,130]]}],"content":"old","ids":["block"]}}).to_string();
    let (mut db, id, asset) = seed(tmp.path(), &raw);
    let version = db
        .pdf_input(id, 1, asset)
        .unwrap()
        .render(1, None)
        .unwrap()
        .version;
    let workspace = db
        .books()
        .unwrap()
        .into_iter()
        .find(|b| b.id == db.get(id).unwrap().book)
        .unwrap()
        .workspace
        .unwrap();
    let other = db.add_workspace_book(workspace, "other").unwrap();
    let note = json!({"ID":"second","Spec":"2","Type":"NodeDocument","Children":[
        {"ID":"block","Type":"NodeParagraph","Children":[{"Type":"NodeTextMark","TextMarkType":"file-annotation-ref","TextMarkTextContent":"other","TextMarkFileAnnotationRefID":format!("assets/x.pdf/{ANNOTATION}")}]}]});
    db.import(other, vec![note.to_string()]).unwrap();
    let scan = || db.pdf_impact(id, 1, asset, &version, ANNOTATION).unwrap();
    let impact = scan();
    assert_eq!(impact.blocks, 0);
    assert!(!impact.hidden);
    assert_eq!(impact.related, 1);
    let staged = db
        .pdf_input(id, 1, asset)
        .unwrap()
        .prepare(
            &version,
            Edit::RemoveConfirmed {
                annotation: ANNOTATION.into(),
                token: impact.token,
            },
        )
        .unwrap();
    db.change_book(
        other,
        &db.book_catalog().unwrap().stamp,
        obobsang::book_state::Change::Close,
    )
    .unwrap();
    assert!(scan().hidden);
    assert!(db.pdf_commit(staged).is_err());
}

#[test]
fn ipc_edits_accept_partial_patches_and_reject_arbitrary_fields() {
    let base = json!({"kind":"update","annotation":ANNOTATION,"border":true});
    assert!(matches!(
        serde_json::from_value::<Edit>(base.clone()),
        Ok(Edit::Update {
            color: None,
            border: Some(true),
            ..
        })
    ));
    let mut bad = base;
    bad["ids"] = json!([]);
    assert!(serde_json::from_value::<Edit>(bad).is_err());
    let mark = json!({"kind":"mark","pages":[{"page":1,"rects":[[0,0,1,1]]}],"text":"x","area":false,"border":true,"color":1,"note":null});
    assert!(serde_json::from_value::<Edit>(mark).is_ok());
    assert!(
        serde_json::from_value::<Edit>(
            json!({"kind":"remove_confirmed","annotation":ANNOTATION,"token":"digest"})
        )
        .is_ok()
    );
}
