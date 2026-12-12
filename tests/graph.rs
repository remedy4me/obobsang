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
    let both = db.links(ids[0]).unwrap();
    assert_eq!(both.iter().filter(|l| l.id == ids[1]).count(), 2);
    assert_eq!(both.iter().filter(|l| l.incoming).count(), 2);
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
    let links = db.links(ids[1]).unwrap();
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].id, ids[0]);
    assert!(db.links(a).unwrap().is_empty());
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
    assert!(db.links(d).unwrap().is_empty());
    assert!(db.links(a).unwrap().is_empty());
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

#[test]
fn workspace_graph_isolated_books_directed_weights_and_trash() {
    let mut db = Store::open(":memory:").unwrap();
    assert!(db.global_graph(999, true).is_err());
    assert!(db.global_graph(1, false).unwrap().nodes.is_empty());
    db.import(
        1,
        vec![doc("outside", &["B"]).replace("outside-block", "B-block")],
    )
    .unwrap();
    let temp = tempfile::tempdir().unwrap();
    for (book, docs) in [
        (
            "left",
            vec![
                (
                    "A",
                    vec!["A", "B", "B-block", "B-block", "missing", "outside"],
                ),
                ("isolated", vec![]),
            ],
        ),
        ("right", vec![("B", vec!["A"])]),
    ] {
        let dir = temp.path().join("data").join(book);
        std::fs::create_dir_all(dir.join(".siyuan")).unwrap();
        std::fs::write(
            dir.join(".siyuan/conf.json"),
            json!({"name":book}).to_string(),
        )
        .unwrap();
        for (id, refs) in docs {
            std::fs::write(dir.join(format!("{id}.sy")), doc(id, &refs)).unwrap();
        }
    }
    let books = db.import_workspace(temp.path()).unwrap().books;
    let left = db.global_graph(books[0], false).unwrap();
    assert_eq!(left.nodes.len(), 2);
    assert!(left.edges.is_empty());
    let all = db.global_graph(books[1], true).unwrap();
    assert!(!all.truncated);
    assert_eq!(all.nodes.len(), 3);
    assert!(all.nodes.iter().any(|node| node.title == "isolated"));
    assert!(all.nodes.iter().all(|n| books.contains(&n.book_id)));
    let a = all.nodes.iter().find(|node| node.title == "A").unwrap().id;
    let b = all.nodes.iter().find(|node| node.title == "B").unwrap().id;
    let pairs: Vec<_> = all
        .edges
        .iter()
        .map(|e| (e.source, e.target, e.weight))
        .collect();
    assert_eq!(pairs, [(a, b, 2), (b, a, 1)]);
    assert!(db.global_graph(1, true).unwrap().edges.is_empty());
    db.trash(a, 1, true).unwrap();
    let after = db.global_graph(books[0], true).unwrap();
    assert_eq!(after.nodes.len(), 2);
    assert!(after.edges.is_empty());
}

#[test]
fn global_resolution_does_not_redirect_hidden_duplicates() {
    let mut db = Store::open(":memory:").unwrap();
    let old = db.import(1, vec![doc("old", &[])]).unwrap()[0];
    let alt = db.add_book("other").unwrap();
    db.import(1, (0..398).map(|i| doc(&format!("n-{i}"), &[])).collect())
        .unwrap();
    let other = db
        .import(
            alt,
            vec![doc("other", &[]).replace("other-block", "old-block")],
        )
        .unwrap()[0];
    let source = db.import(1, vec![doc("source", &["old-block"])]).unwrap()[0];
    let overview = db.global_graph(1, true).unwrap();
    assert!(overview.nodes_truncated && overview.truncated && !overview.edges_truncated);
    assert_eq!(overview.nodes.len(), 400);
    assert!(overview.nodes.iter().all(|n| n.id != old));
    assert!(overview.edges.is_empty());
    assert_eq!(db.resolve_block(source, "old-block").unwrap(), Some(old));
    db.trash(old, 1, true).unwrap();
    let after = db.global_graph(1, true).unwrap();
    assert!(!after.truncated);
    assert_eq!(
        (after.edges[0].source, after.edges[0].target),
        (source, other)
    );
}

#[test]
fn dense_graph_retains_highest_weights_with_stable_truncation() {
    let mut db = Store::open(":memory:").unwrap();
    let names: Vec<_> = (0..36).map(|i| format!("doc{i}")).collect();
    let names_ref: Vec<_> = names.iter().map(String::as_str).collect();
    let mut files: Vec<_> = names.iter().map(|id| doc(id, &names_ref)).collect();
    let mut last = names_ref;
    last.push("doc0-block");
    files[35] = doc("doc35", &last);
    let ids = db.import(1, files).unwrap();
    let graph = db.global_graph(1, false).unwrap();
    assert!(graph.truncated && graph.edges_truncated && !graph.nodes_truncated);
    assert_eq!(graph.edges.len(), 1200);
    let edge = &graph.edges[0];
    assert_eq!(
        (edge.source, edge.target, edge.weight),
        (ids[35], ids[0], 2)
    );
    assert_eq!(graph.edges, db.global_graph(1, false).unwrap().edges);
}

#[test]
fn scan_limit_drops_partially_resolved_targets() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("graph.sqlite");
    let mut db = Store::open(&file).unwrap();
    db.import(
        1,
        vec![
            doc("z", &[]),
            doc("duplicate", &[]).replace("duplicate-block", "z-block"),
            doc("source", &["z-block"]),
        ],
    )
    .unwrap();
    drop(db);
    // The last permitted candidate is only one of two matches for z-block.
    rusqlite::Connection::open(&file)
        .unwrap()
        .execute(
            "WITH RECURSIVE seq(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM seq WHERE i<8191)
         INSERT INTO source_refs(note,target) SELECT 3,'missing-'||i FROM seq",
            [],
        )
        .unwrap();
    let graph = Store::read_only(&file)
        .unwrap()
        .global_graph(1, true)
        .unwrap();
    assert!(graph.edges_truncated && graph.truncated);
    assert!(graph.edges.is_empty());
}
