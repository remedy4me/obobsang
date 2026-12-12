//! Reproducible, offline workload. Creates only disposable data. On Linux,
//! VmHWM is the process high-water mark including creation and import.
use obobsang::{Draft, Store};
use serde_json::{Value, json};
use std::{env, fs, time::Instant};

// Linux SQLite unlinks private temp files as soon as they are opened.
// Include them in the measurement until their descriptors are closed.
fn scratch() -> u64 {
    fs::read_dir("/proc/self/fd")
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            let name = fs::read_link(&path).ok()?;
            let file = name.file_name()?.to_str()?;
            if !file.starts_with("etilqs_") || !file.ends_with(" (deleted)") {
                return None;
            }
            Some(fs::metadata(path).ok()?.len())
        })
        .sum()
}
fn memory() {
    if let Ok(status) = fs::read_to_string("/proc/self/status") {
        for line in status
            .lines()
            .filter(|s| s.starts_with("VmRSS:") || s.starts_with("VmHWM:"))
        {
            print!("  {line}");
        }
    }
    println!("  SQLite temp: {} KiB", scratch() / 1024);
}
fn measured<T>(label: &str, f: impl FnOnce() -> T) -> T {
    let start = Instant::now();
    let result = f();
    print!(
        "{label:<28} {:9.2} ms",
        start.elapsed().as_secs_f64() * 1000.
    );
    memory();
    result
}
fn search(db: &Store, label: &str, request: Value, expected: usize) {
    let result = measured(label, || {
        db.api("/api/search/fullTextSearchBlock", &request)
    });
    assert_eq!(result["code"], 0, "{result}");
    assert_eq!(result["data"]["matchedRootCount"], expected);
}
// Optional second pass. Cancel a real reader while its index is spilling,
// not a completed or queued request. Use a large fixture (10,000 notes).
fn cancel_during_index(path: std::path::PathBuf) {
    let sessions = obobsang::search::Sessions::default();
    let handle = sessions.open("bench").unwrap();
    let worker = std::thread::spawn(move || handle.query(&path, &json!({"query":"设计"})));
    while scratch() == 0 && !worker.is_finished() {
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    print!("before cancellation");
    memory();
    measured("cancel and join", || {
        sessions.close("bench");
        let error = worker
            .join()
            .unwrap()
            .expect_err("no active search detected; use a large dataset and Linux /proc");
        assert!(error.to_string().contains("已取消"), "{error}");
    });
    assert_eq!(scratch(), 0, "cancelled search retained temporary files");
}
fn main() {
    let n = env::args()
        .nth(1)
        .map(|s| s.parse::<usize>().unwrap())
        .unwrap_or(10_000);
    assert!((1..=100_000).contains(&n));
    let graph = env::args().nth(2).as_deref() == Some("--graph");
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("data");
    let book = data.join("20261212121212-box0001");
    let path = tmp.path().join("notes.sqlite");
    let id = |i: usize, j: usize| format!("20261212121212-{:07}", i * 10 + j);
    println!("{n} documents, {} blocks", n * 6);
    measured("generate", || {
        fs::create_dir_all(book.join(".siyuan")).unwrap();
        fs::write(book.join(".siyuan/conf.json"), r#"{"name":"基准测试"}"#).unwrap();
        for i in 0..n {
            let key = id(i, 0);
            let children=(1..=5).map(|j|{
                let mut node=json!({"ID":id(i,j),"Type":"NodeParagraph",
                    "Properties":{"id":id(i,j),"updated":"20261212121212"},
                    "Children":[{"Type":"NodeText","Data":format!("中文设计笔记 {i} 项目 {j} · Rust FTS5 full-text search. 记录决策和验证结果，支持中英文。")}]});
                if j==1{node["Type"]=json!("NodeHeading");node["HeadingLevel"]=json!(2);}
                if graph && j==2 {
                    node["Children"][0]=json!({"Type":"NodeTextMark","TextMarkType":"block-ref","TextMarkBlockRefID":id((i+1)%n,3),
                        "TextMarkBlockRefSubtype":"s","TextMarkTextContent":format!("关联笔记{i:06}")});
                }
                if graph && j==3 {node["Children"][0]["Data"]=json!(format!("提及 设计记录{:06}",(i+2)%n));}
                if j==5{node["Children"][0]["Data"]=json!(format!("唯一编号{i:06} 项目检索"));}
                node
            }).collect::<Vec<_>>();
            let doc = json!({"ID":key,"Type":"NodeDocument","Spec":"2",
                "Properties":{"title":format!("设计记录{i:06}"),"id":key,"updated":"20261212121212"},"Children":children});
            fs::write(book.join(format!("{key}.sy")), doc.to_string()).unwrap();
        }
    });
    let db = measured("import", || {
        let mut db = Store::open(&path).unwrap();
        let report = db.import_workspace(&data).unwrap();
        assert_eq!(report.notes, n);
        db
    });
    let api = measured("open read-only", || Store::read_only(&path).unwrap());
    if graph {
        // One reference and one unlinked mention per note, forming a ring.
        assert!(n >= 401);
        let page = measured("desktop global", || api.global_graph(2, true).unwrap());
        assert_eq!(page.nodes.len(), 400);
        assert!(page.nodes_truncated);
        let first = measured("older title", || {
            api.global_graph_filter(2, true, "设计记录000000").unwrap()
        });
        assert_eq!(first.nodes.len(), 1);
        let focus = first.nodes[0].id;
        let local = measured("desktop local", || api.graph(focus).unwrap());
        assert_eq!(local.total, 2);
        assert_eq!(scratch(), 0, "ordinary desktop graphs built a search index");
        let sessions = obobsang::search::Sessions::default();
        let handle = sessions.open("bench").unwrap();
        for (label, mentions) in [
            ("explicit mentions", true),
            ("explicit backlinks", false),
            ("warm mentions", true),
        ] {
            let hits = measured(label, || {
                handle
                    .query(
                        &path,
                        &json!({"navigation":true,"note":focus,"mentions":mentions}),
                    )
                    .unwrap()
            });
            assert_eq!(hits["total"], 1, "{hits}");
        }
        measured("close panel", || sessions.close("bench"));
        assert_eq!(
            scratch(),
            0,
            "graph navigation reader retained temporary files"
        );
        return;
    }
    let q = json!({"query":format!("唯一编号{:06}",n-1)});
    search(&api, "cold keyword", q.clone(), 1);
    search(&api, "warm keyword", q.clone(), 1);
    search(
        &api,
        "common keyword",
        json!({"query":"设计","pageSize":32}),
        n,
    );
    search(
        &api,
        "common next page",
        json!({"query":"设计","pageSize":32,"page":2}),
        n,
    );
    search(
        &api,
        "boolean",
        json!({"query":"Rust AND 项目","method":1,"orderBy":3}),
        n,
    );
    search(&api, "multi-term", json!({"query":"记录 唯一编号"}), n);
    search(
        &api,
        "regexp",
        json!({"query":"唯一编号[0-9]{6}","method":3}),
        n,
    );
    let note = db.tree(2).unwrap().into_iter().next().unwrap().id;
    let original = db.get(note).unwrap();
    measured("save one title", || {
        db.save(
            note,
            original.revision,
            Draft {
                title: "修改标题唯一命中".into(),
                body: original.body,
            },
        )
        .unwrap()
    });
    search(
        &api,
        "incremental update",
        json!({"query":"标题唯一命中"}),
        1,
    );
    search(&api, "after update warm", q, 1);
    measured("release index", || api.clear_full_search());
    assert_eq!(scratch(), 0, "temp files remained after index release");
    drop(api);
    drop(db);
    if env::args().nth(2).as_deref() == Some("--cancel") {
        cancel_during_index(path);
    }
    print!("all stores closed");
    memory();
}
