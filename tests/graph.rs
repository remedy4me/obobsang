use obobsang::{Store, blocks::Edit};
use serde_json::json;

fn doc(id: &str, refs: &[&str]) -> String {
    let marks:Vec<_>=refs.iter().map(|target|json!({"Type":"NodeTextMark","TextMarkType":"block-ref","TextMarkBlockRefID":target,"TextMarkTextContent":"ref"})).collect();
    json!({"ID":id,"Type":"NodeDocument","Properties":{"title":id},"Spec":"2","Children":[{"ID":format!("{id}-block"),"Type":"NodeParagraph","Children":marks}]}).to_string()
}

#[test]
fn directed_counts_follow_edits_and_trash() {
    let mut db = Store::open(":memory:").unwrap();
    let ids = db
        .import(
            1,
            vec![
                doc("A", &["B", "B-block", "B", "A", "missing"]),
                doc("B", &["A"]),
                doc("C", &["A-block"]),
                doc("D", &["C"]),
            ],
        )
        .unwrap();
    let g = db.graph(ids[0]).unwrap();
    assert_eq!(g.total, 2);
    assert_eq!(g.title, "A");
    let b = &g.neighbors[0];
    assert_eq!((b.id, b.incoming, b.outgoing), (ids[1], 1, 2));
    let c = &g.neighbors[1];
    assert_eq!((c.id, c.incoming, c.outgoing), (ids[2], 1, 0));
    db.trash(ids[1], 1, true).unwrap();
    assert!(db.graph(ids[1]).is_err());
    assert_eq!(db.graph(ids[0]).unwrap().total, 1);
    db.edit(ids[2], 1, vec![Edit::Delete { index: 0 }]).unwrap();
    let empty = db.graph(ids[0]).unwrap();
    assert_eq!(empty.total, 0);
    assert!(empty.neighbors.is_empty());
    db.restore(ids[2], 2, 1).unwrap();
    assert_eq!(db.graph(ids[0]).unwrap().neighbors[0].id, ids[2]);
}

#[test]
fn duplicate_blocks_choose_source_notebook_and_ignore_other_workspaces() {
    let mut db = Store::open(":memory:").unwrap();
    let a = db.import(1, vec![doc("A", &[])]).unwrap()[0];
    let book = db.add_book("Books").unwrap();
    let ids = db
        .import(
            book,
            vec![
                doc("B", &[]).replace("B-block", "A-block"),
                doc("C", &["A-block"]),
            ],
        )
        .unwrap();
    assert_eq!(db.graph(ids[1]).unwrap().neighbors[0].id, ids[0]);
    assert_eq!(db.graph(a).unwrap().total, 0);
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("data/test/.siyuan");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("conf.json"), r#"{"name":"独立笔记本"}"#).unwrap();
    std::fs::write(dir.parent().unwrap().join("D.sy"), doc("D", &["A"])).unwrap();
    let book = db.import_workspace(root.path()).unwrap().books[0];
    let d = db.list(Some(book), false, "", 0).unwrap()[0].id;
    assert_eq!(db.graph(a).unwrap().total, 0);
    assert_eq!(db.graph(d).unwrap().total, 0);
}

#[test]
fn graph_payload_is_bounded_and_reports_total() {
    let mut db = Store::open(":memory:").unwrap();
    let id = db.import(1, vec![doc("root", &[])]).unwrap()[0];
    db.import(
        1,
        (0..251)
            .map(|i| doc(&format!("doc-{i:03}"), &["root"]))
            .collect(),
    )
    .unwrap();
    let graph = db.graph(id).unwrap();
    assert_eq!(graph.total, 251);
    assert_eq!(graph.neighbors.len(), 250);
    assert_eq!(graph.neighbors[249].title, "doc-249");
}
