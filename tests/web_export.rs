use obobsang::{Draft, Store, book_state::Change, web_export::Options};
use serde_json::{Value, json};
use std::{fs, path::Path};
use tempfile::tempdir;

const PNG: &[u8] = include_bytes!("fixtures/ocr-eng.png");
fn draft(title: &str, body: &str) -> Draft {
    Draft {
        title: title.into(),
        body: body.into(),
    }
}
fn preview(db: &Store, id: i64, tree: bool) -> Options {
    let plan = db
        .preview_html(id, db.get(id).unwrap().revision, tree)
        .unwrap();
    Options {
        token: plan.token,
        tree,
        images: vec![],
        links: false,
        toc: true,
    }
}
fn render(db: &Store, id: i64, options: Options) -> String {
    db.prepare_html(id, db.get(id).unwrap().revision, options)
        .unwrap()
        .render()
        .unwrap()
}
fn doc(id: &str, children: Value) -> String {
    json!({"Type":"NodeDocument","ID":id,"Spec":"2","Properties":{"title":id,"custom-secret":"PRIVATE-META"},"Children":children}).to_string()
}
fn image(path: &str) -> Value {
    json!({"Type":"NodeImage","Children":[{"Type":"NodeLinkText","Data":"图\" onerror=\"x"},{"Type":"NodeLinkDest","Data":path}]})
}
fn link(dest: &str) -> Value {
    json!({"Type":"NodeTextMark","TextMarkType":"a","TextMarkTextContent":"文本","TextMarkAHref":dest})
}
fn file(root: &Path, path: &str, data: impl AsRef<[u8]>) {
    let dest = root.join(path);
    fs::create_dir_all(dest.parent().unwrap()).unwrap();
    fs::write(dest, data).unwrap();
}
#[test]
fn plain_text_is_inert_and_uninitialized_and_output_is_unique() {
    let db = Store::open(":memory:").unwrap();
    let id = db
        .create(
            1,
            draft(
                "中文 </title><img>",
                "a\n\n <script>alert(0)</script> **text**",
            ),
        )
        .unwrap();
    let root = tempdir().unwrap();
    let save = || {
        db.prepare_html(id, 1, preview(&db, id, false))
            .unwrap()
            .save(root.path())
            .unwrap()
    };
    let first = save();
    assert_ne!(first, save());
    let html = fs::read_to_string(first).unwrap();
    assert!(html.contains("中文 &lt;/title&gt;&lt;img&gt;"));
    assert!(html.contains("a\n\n &lt;script&gt;alert(0)&lt;/script&gt; **text**"));
    assert!(html.contains("default-src 'none'") && html.contains("@media print"));
    assert!(!html.contains("<script") && !html.contains("<img"));
    assert!(!db.get(id).unwrap().structured);
    assert!(db.history(id).unwrap().is_empty());
}
#[test]
fn only_opted_in_public_web_links_are_clickable() {
    let mut db = Store::open(":memory:").unwrap();
    let mut nodes = vec![link("https://example.org/a?x=1&amp;y=2")];
    for raw in [
        "javascript:alert(1)",
        "file:///home/me/key",
        "//example.com",
        "https://user@host.example",
        "http://127.0.0.1",
        "http://localhost",
        "https://[::1]",
        "https://intranet.local",
        "https://x.com:8000",
        "data:text/html,z",
        "https://x.org/\n",
    ] {
        nodes.push(link(raw))
    }
    for raw in [
        "file:///tmp/private.png",
        "assets/%2e%2e/a.png",
        "assets/a%2fb.png",
        "assets/%255cprivate.png",
        "https://example.org/a.png",
        "assets/image.svg",
        "assets/x.png?box=other",
    ] {
        nodes.push(image(raw));
    }
    let raw = doc(
        "page",
        json!([
            {"Type":"NodeParagraph","ID":"section","Properties":{"style":"background:url(file:)"},"Children":nodes},
            {"Type":"NodeHTMLBlock","ID":"raw","Data":"<script>raw</script>"},
            {"Type":"NodeBlockQueryEmbed","ID":"query","Children":[{"Type":"NodeBlockQueryEmbedScript","Data":"PRIVATE-QUERY"}]},
            {"Type":"NodeIFrame","ID":"frame","Data":"<iframe src='file:///tmp/private'></iframe>"}
        ]),
    );
    let id = db.import(1, vec![raw]).unwrap()[0];
    let report = db.preview_html(id, 1, false).unwrap();
    assert_eq!(
        report.domains.into_iter().collect::<Vec<_>>(),
        ["example.org"]
    );
    assert!(report.images.is_empty());
    assert_eq!(report.blocked, 18);
    assert_eq!(report.simplified, 2);
    for links in [true, false] {
        let mut options = preview(&db, id, false);
        options.links = links;
        let html = render(&db, id, options);
        assert_eq!(
            html.contains("href=\"https://example.org/a?x=1&amp;y=2\""),
            links
        );
        assert_eq!(html.contains("example.org"), links);
        assert!(html.contains("&lt;script&gt;raw&lt;/script&gt;"));
        for marker in [
            "file:",
            "PRIVATE-",
            "src=",
            "<iframe",
            "<script",
            "javascript:",
            "background:url(",
            "data:text",
            "127.0.0.1",
            "localhost",
            "user@",
            "private.png",
        ] {
            assert!(!html.contains(marker), "{marker}")
        }
    }
}
#[test]
fn tree_links_only_to_unique_in_scope_targets_and_includes_no_extra_documents() {
    let mut db = Store::open(":memory:").unwrap();
    let reference = |target: &str| json!({"Type":"NodeTextMark","TextMarkType":"block-ref","TextMarkBlockRefID":target,"TextMarkTextContent":"锚文本"});
    let ids=db.import(1,vec![
        doc("root",json!([{"Type":"NodeHeading","ID":"heading","HeadingLevel":2,"Children":[{"Type":"NodeText","Data":"标题 <A>"}]},{"Type":"NodeParagraph","ID":"item","Children":[reference("heading"),reference("inner"),reference("outside"),link("siyuan://blocks/inner?x=1")]}])),
        doc("child",json!([{"Type":"NodeParagraph","ID":"inner","Children":[{"Type":"NodeText","Data":"child body"}]}])),
        doc("outside",json!([{"Type":"NodeParagraph","ID":"other","Children":[{"Type":"NodeText","Data":"not requested"}]}]))
    ]).unwrap();
    let id = ids[0];
    db.move_note(ids[1], 1, Some(id), 1).unwrap();
    for tree in [false, true] {
        let plan = db.preview_html(id, 1, tree).unwrap();
        assert_eq!(plan.unresolved, if tree { 1 } else { 3 });
        let html = render(&db, id, preview(&db, id, tree));
        assert!(html.contains("标题 &lt;A&gt;") && html.contains("href=\"#s2\""));
        assert_eq!(html.contains("child body"), tree);
        assert_eq!(
            html.matches("href=\"#s5\"").count(),
            if tree { 2 } else { 0 }
        );
        assert!(!html.contains("not requested") && !html.contains("siyuan://"));
    }
    let stale = preview(&db, id, true);
    db.trash(ids[1], 2, true).unwrap();
    assert!(db.prepare_html(id, 1, stale).is_err());
    assert_eq!(db.preview_html(id, 1, true).unwrap().pages.len(), 1);
    assert!(db.preview_html(ids[1], 3, false).is_err());
}
#[test]
fn images_are_explicit_per_document_scoped_and_checked_at_commit() {
    let root = tempdir().unwrap();
    let path = root.path();
    file(path, "a/.siyuan/conf.json", r#"{"name":"scope"}"#);
    file(
        path,
        "a/page.sy",
        doc(
            "page",
            json!([{"Type":"NodeParagraph","ID":"para","Children":[image("assets/a%20b.png"),image("assets/a%20b.png"),image("assets/bad.png")]}]),
        ),
    );
    file(path, "a/page/assets/a b.png", PNG);
    file(path, "a/assets/a b.png", b"wrong");
    file(path, "assets/a b.png", b"wrong");
    file(path, "a/assets/bad.png", b"<html>bad</html>");
    file(path, "assets/unrelated.png", PNG);
    let mut db = Store::open(":memory:").unwrap();
    let book = db.import_workspace(path).unwrap().books[0];
    let id = db.tree(book).unwrap()[0].id;
    let report = db.preview_html(id, 1, false).unwrap();
    assert_eq!(report.images.len(), 2);
    assert_eq!(report.images[0].scope, "文档");
    assert_eq!(report.images[0].count, 2);
    assert_eq!(report.images[1].scope, "笔记本");
    assert!(!render(&db, id, preview(&db, id, false)).contains("data:image/"));
    for images in [vec![1], vec![0, 0], vec![2], vec![usize::MAX]] {
        let mut options = preview(&db, id, false);
        options.images = images;
        assert!(db.prepare_html(id, 1, options).is_err())
    }
    let mut options = preview(&db, id, false);
    options.images = vec![0];
    let html = render(&db, id, options);
    assert_eq!(html.matches("src=\"data:image/png;base64,").count(), 2);
    assert!(!html.contains("assets/") && !html.contains("onerror=\"x"));
    assert_eq!(fs::read(path.join("a/page/assets/a b.png")).unwrap(), PNG);
}
#[test]
fn attached_images_are_scoped_and_stale_previews_cannot_export_closed_books() {
    let db = Store::open(":memory:").unwrap();
    let id = db.create(1, draft("文档", "正文")).unwrap();
    db.attach(id, 1, "scan.png", PNG).unwrap();
    let mut options = preview(&db, id, false);
    options.images = vec![0];
    assert!(render(&db, id, options).contains("src=\"data:image/png;base64,"));
    db.add_book("新笔记本").unwrap();
    let stale = preview(&db, id, false);
    db.change_book(1, &db.book_catalog().unwrap().stamp, Change::Close)
        .unwrap();
    assert!(db.preview_html(id, 2, false).is_err());
    db.change_book(1, &db.book_catalog().unwrap().stamp, Change::Open)
        .unwrap();
    assert!(db.prepare_html(id, 2, stale).is_err());
}
#[test]
fn nested_structured_content_uses_native_blocks_without_metadata() {
    let mut db = Store::open(":memory:").unwrap();
    let ids = db
        .import(
            1,
            vec![
                include_str!("fixtures/rich-table.sy").into(),
                include_str!("fixtures/nested.sy").into(),
            ],
        )
        .unwrap();
    let table = render(&db, ids[0], preview(&db, ids[0], false));
    assert!(
        table.contains("<table ") && table.contains("<th>项目</th>") && table.contains("第一项")
    );
    let nested = render(&db, ids[1], preview(&db, ids[1], false));
    assert!(nested.contains("<li ") && nested.contains("<blockquote "));
}
#[test]
fn stale_scope_content_and_conflicting_anchors() {
    let dir = tempdir().unwrap();
    let dbpath = dir.path().join("profile.sqlite");
    let mut db = Store::open(&dbpath).unwrap();
    let other = Store::open(&dbpath).unwrap();
    let raw = doc(
        "root",
        json!([
            {"Type":"NodeParagraph","ID":"same","Children":[{"Type":"NodeTextMark","TextMarkType":"block-ref","TextMarkBlockRefID":"same","TextMarkTextContent":"ambiguous"}]},
            {"Type":"NodeParagraph","ID":"same","Children":[]}
        ]),
    );
    let id = db.import(1, vec![raw]).unwrap()[0];
    let child = other.create(1, draft("child", "first")).unwrap();
    db.move_note(child, 1, Some(id), 1).unwrap();
    let stale = preview(&db, id, true);
    assert_eq!(db.preview_html(id, 1, true).unwrap().unresolved, 1);
    other.save(child, 2, draft("changed", "second")).unwrap();
    assert!(db.prepare_html(id, 1, stale).is_err());
    let mut single = preview(&db, id, false);
    single.tree = true;
    assert!(db.prepare_html(id, 1, single).is_err());
    let mut fresh = preview(&db, id, true);
    fresh.toc = false;
    let html = render(&db, id, fresh);
    assert!(html.contains("second") && html.contains("ambiguous〔未收录〕"));
    assert!(!html.contains("<nav") && !html.contains("href=\"#s"));
}
#[test]
fn limit_scope_and_do_not_materialize_plain_documents() {
    let mut db = Store::open(":memory:").unwrap();
    let id = db.create(1, draft("root", "")).unwrap();
    for i in 0..256 {
        let child = db.create(1, draft(&format!("child {i}"), "")).unwrap();
        db.move_note(child, 1, Some(id), 1).unwrap();
    }
    assert!(db.preview_html(id, 1, true).is_err());
    assert_eq!(db.preview_html(id, 1, false).unwrap().pages.len(), 1);
    assert!(!db.get(id).unwrap().structured);
}
#[test]
fn tagged_title_and_hidden_metadata_and_script_like_text() {
    let mut db = Store::open(":memory:").unwrap();
    let id = db
        .import(1, vec![include_str!("fixtures/rich-title.sy").into()])
        .unwrap()[0];
    let plan = db.preview_html(id, 1, false).unwrap();
    assert_eq!((plan.formulas, plan.unresolved), (1, 0));
    let html = render(&db, id, preview(&db, id, false));
    assert!(html.contains("计划 A/B &amp; ") && html.contains("<strong><em>预算</em></strong>"));
    assert!(html.contains("href=\"#s2\">正文</a>"));
    assert!(
        !html.contains("仅备注可见")
            && !html.contains("TextMark")
            && !html.contains("unsafe-inline")
    );
}
#[cfg(unix)]
#[test]
fn directory_link_is_rejected() {
    let dir = tempdir().unwrap();
    let dest = dir.path().join("folder");
    std::os::unix::fs::symlink(dir.path(), &dest).unwrap();
    let db = Store::open(":memory:").unwrap();
    let id = db.create(1, draft("local", "body")).unwrap();
    assert!(
        db.prepare_html(id, 1, preview(&db, id, false))
            .unwrap()
            .save(&dest)
            .is_err()
    );
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn rich_cells_follow_authoritative_text_but_never_reveal_private_sources() {
    let mut db = Store::open(":memory:").unwrap();
    let cell = |source: &str, children: Value| {
        json!({"Type":"NodeTableCell",
        "TableCellRich":{"spec":1,"format":"kramdown","content":source},"Children":children})
    };
    let raw = json!({"Type":"NodeDocument","Spec":"7","ID":"rich","Properties":{"title":"表"},
    "Children":[{"Type":"NodeTable","Children":[{"Type":"NodeTableRow","Children":[
        cell("**更新**",json!([{"Type":"NodeText","Data":"过期"}])),
        cell("正文{: custom-note=\"保密内容\"}",json!([])),
        cell("<span data-inline-memo-content=\"保密内容\">正文</span>",json!([
            {"Type":"NodeText","Data":"正文"},
            {"Type":"NodeInlineHTML","Data":"保密内容"},
            {"Type":"NodeKramdownSpanIAL","Data":"保密内容"}
        ]))
    ]}]}]});
    let id = db.import(1, vec![raw.to_string()]).unwrap()[0];
    let html = render(&db, id, preview(&db, id, false));
    assert!(html.contains("<strong>更新</strong>") && html.contains("正文"));
    assert!(!html.contains("保密内容") && !html.contains("过期"));
}
