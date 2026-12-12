use obobsang::{Draft, Error, Store};
fn draft(body: &str) -> Draft {
    Draft {
        title: "标题".into(),
        body: body.into(),
    }
}
fn db() -> Store {
    Store::open(":memory:").unwrap()
}

#[test]
fn persistence_and_stale_edits() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("notes.sqlite");
    let a = Store::open(&file).unwrap();
    let id = a.create(1, draft("first")).unwrap();
    let b = Store::open(&file).unwrap();
    let prev = b.get(id).unwrap();
    a.save(id, 1, draft("new")).unwrap();
    assert!(matches!(
        b.save(id, prev.revision, draft("lost")),
        Err(Error::Conflict)
    ));
    assert!(matches!(b.trash(id, 1, true), Err(Error::Conflict)));
    drop((a, b));
    assert_eq!(Store::open(file).unwrap().get(id).unwrap().body, "new");
}
#[test]
fn literal_search_book_isolation_and_trash() {
    let s = db();
    let book = s.add_book("旅行").unwrap();
    assert!(s.add_book(" 旅行 ").is_err());
    let id = s.create(book, draft("云端开发 %_ abc \"xyz\"")).unwrap();
    for q in ["端", "云端", "端开发", "%_", "ABC", "\"xyz\""] {
        assert_eq!(s.list(None, false, q, 0).unwrap()[0].id, id);
    }
    assert!(s.list(Some(1), false, "", 0).unwrap().is_empty());
    s.save(id, 1, draft("晴天")).unwrap();
    assert!(s.list(None, false, "云端开发", 0).unwrap().is_empty());
    s.trash(id, 2, true).unwrap();
    assert!(s.list(None, false, "", 0).unwrap().is_empty());
    assert_eq!(s.list(None, true, "晴天", 0).unwrap().len(), 1);
    assert!(s.save(id, 3, draft("oops")).is_err());
    s.trash(id, 3, false).unwrap();
    assert_eq!(s.get(id).unwrap().body, "晴天");
}
#[test]
fn restore_is_itself_reversible() {
    let s = db();
    let id = s.create(1, draft("0")).unwrap();
    for n in 1..=35 {
        s.save(id, n, draft(&n.to_string())).unwrap();
    }
    assert_eq!(s.history(id).unwrap().len(), 30);
    s.restore(id, 36, 10).unwrap();
    assert_eq!(s.get(id).unwrap().body, "9");
    s.restore(id, 37, 36).unwrap();
    assert_eq!(s.get(id).unwrap().body, "35");
}
#[test]
fn import_is_atomic_and_preserves_original() {
    let mut s = db();
    let raw = r#"{"Type":"NodeDocument","ID":"abc","Spec":"2","Children":[{"Type":"NodeHeading","HeadingLevel":2,"Children":[{"Type":"NodeText","Data":"你好"},{"Type":"NodeTextMark","TextMarkTextContent":"世界"}]}]}"#;
    for bad in ["{}", raw, "not-json"] {
        assert!(s.import(1, vec![raw.into(), bad.into()]).is_err());
        assert!(s.list(None, false, "", 0).unwrap().is_empty());
    }
    let id = s.import(1, vec![raw.into()]).unwrap()[0];
    assert_eq!(s.get(id).unwrap().body, "## 你好世界");
    s.save(id, 1, draft("edited")).unwrap();
    assert_eq!(s.original(id).unwrap(), raw);
}

#[test]
fn source_references_resolve_in_either_order() {
    let mut s = db();
    let first = r#"{"Type":"NodeDocument","ID":"a","Spec":"5","Children":[{"Type":"NodeTextMark","TextMarkBlockRefID":"nested"}]}"#;
    let second = r#"{"Type":"NodeDocument","ID":"b","Spec":"3","Children":[{"Type":"NodeParagraph","ID":"nested"}]}"#;
    let a = s.import(1, vec![first.into()]).unwrap()[0];
    assert!(s.links(a).unwrap().is_empty());
    let b = s.import(1, vec![second.into()]).unwrap()[0];
    let outgoing = &s.links(a).unwrap()[0];
    assert_eq!(outgoing.id, b);
    assert!(!outgoing.incoming);
    let incoming = &s.links(b).unwrap()[0];
    assert_eq!(incoming.id, a);
    assert!(incoming.incoming);
    s.trash(b, 1, true).unwrap();
    assert!(s.links(a).unwrap().is_empty());
}
