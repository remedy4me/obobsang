use obobsang::{Draft, Store, blocks::Edit};
use serde_json::json;

fn fixture() -> (Store, i64) {
    let mut db = Store::open(":memory:").unwrap();
    let input = json!({"Type":"NodeDocument","ID":"root","Properties":{"title":"Project 标题"},"Spec":"2","Children":[
        {"Type":"NodeHeading","ID":"head","HeadingLevel":2,"Children":[{"Type":"NodeText","Data":"Project 的开头"}]},
        {"Type":"NodeList","Children":[{"Type":"NodeListItem","Children":[{"Type":"NodeParagraph","ID":"inner","Children":[
            {"Type":"NodeText","Data":"边界🌱中"},
            {"Type":"NodeTextMark","TextMarkType":"strong","TextMarkTextContent":"文检索"},
            {"Type":"NodeTextMark","TextMarkType":"tag strong","TextMarkTextContent":"Project/开发"}
        ]}]}]},
        {"Type":"NodeCodeBlock","ID":"code","Children":[{"Type":"NodeCodeBlockCode","Data":"let s = \"Project\";"}]}
    ]});
    let id = db.import(1, vec![input.to_string()]).unwrap()[0];
    (db, id)
}

#[test]
fn search_finds_title_nested_text_and_context() {
    let (db, id) = fixture();
    let rows = db.search(None, "PROJECT", "", "", None).unwrap().hits;
    assert_eq!(rows.len(), 4);
    assert_eq!(rows[0].block, "root");
    assert_eq!(rows[1].kind, "NodeHeading");
    assert_eq!(rows[2].block, "inner");
    assert_eq!(rows[2].previous, "Project 的开头");
    assert!(rows[2].following.starts_with("let s"));
    assert_eq!(rows[3].kind, "NodeCodeBlock");
    for word in ["中文检索", "中文", "🌱"] {
        let hits = db
            .search(Some(1), word, "NodeParagraph", "", None)
            .unwrap()
            .hits;
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, id);
        assert_eq!(hits[0].matched, word);
        assert_eq!(hits[0].block, "inner");
    }
    assert_eq!(
        db.search(None, "\"Project\"", "", "", None)
            .unwrap()
            .hits
            .len(),
        1
    );
    assert!(db.search(None, "", "", "", None).is_err());
    assert!(db.search(None, "", "unsupported", "", None).is_err());
}

#[test]
fn tags_scope_and_live_index() {
    let (db, id) = fixture();
    let rows = db.search(None, "", "", "#project#", None).unwrap().hits;
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].kind, "NodeDocument");
    assert_eq!(rows[1].block, "inner");
    assert!(
        db.search(None, "", "", "proj", None)
            .unwrap()
            .hits
            .is_empty()
    );
    assert_eq!(
        db.search(None, "", "NodeHeading", "", None)
            .unwrap()
            .hits
            .len(),
        1
    );
    assert!(
        db.search(None, "", "NodeHeading", "project", None)
            .unwrap()
            .hits
            .is_empty()
    );
    let book = db.add_book("Plain").unwrap();
    db.create(
        book,
        Draft {
            title: "A".into(),
            body: "Project/开发".into(),
        },
    )
    .unwrap();
    let rows = db.search(Some(book), "project", "", "", None).unwrap().hits;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].block, "");
    assert!(
        db.search(Some(book), "", "", "project", None)
            .unwrap()
            .hits
            .is_empty()
    );
    db.edit(
        id,
        1,
        vec![Edit::Text {
            path: vec![0, 0],
            text: "新标题块".into(),
        }],
    )
    .unwrap();
    assert_eq!(
        db.search(None, "新标题块", "", "", None).unwrap().hits[0].block,
        "head"
    );
    db.trash(id, 2, true).unwrap();
    assert!(
        db.search(None, "新标题块", "", "", None)
            .unwrap()
            .hits
            .is_empty()
    );
}

#[test]
fn cursor_resumes_inside_document_and_after_filtered_pages() {
    let mut db = Store::open(":memory:").unwrap();
    let children:Vec<_>=(0..52).map(|i|json!({"Type":"NodeHeading","ID":i.to_string(),"Children":[{"Type":"NodeText","Data":"match"}]})).collect();
    db.import(
        1,
        vec![json!({"Type":"NodeDocument","ID":"long","Spec":"2","Children":children}).to_string()],
    )
    .unwrap();
    for _ in 0..64 {
        db.create(
            1,
            Draft {
                title: "match".into(),
                body: "".into(),
            },
        )
        .unwrap();
    }
    let page = |cursor| db.search(None, "match", "NodeHeading", "", cursor).unwrap();
    let first = page(None);
    assert!(first.hits.is_empty());
    let second = page(first.next);
    assert_eq!(second.hits.len(), 50);
    let third = page(second.next);
    assert_eq!(third.hits.len(), 2);
    assert_eq!(third.hits[0].block, "50");
    assert!(third.next.is_none());
}
