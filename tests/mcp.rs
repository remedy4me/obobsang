use obobsang::{Store, mcp::serve, md_import::TextFile};
use serde_json::{Value, json};
use std::io::BufReader;

fn initialize(version: &str) -> Value {
    json!({"jsonrpc":"2.0","id":"init","method":"initialize","params":{
        "protocolVersion":version,"capabilities":{},"clientInfo":{"name":"test","version":"1.0"}
    }})
}
fn initialized() -> Value {
    json!({"jsonrpc":"2.0","method":"notifications/initialized"})
}
fn call(id: u32, name: &str, args: Value) -> Value {
    json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":name,"arguments":args}})
}
fn exchange(db: &Store, lines: &[Value]) -> Vec<Value> {
    let input = lines
        .iter()
        .map(Value::to_string)
        .collect::<Vec<_>>()
        .join("\n");
    let mut output = vec![];
    serve(db, input.as_bytes(), &mut output).unwrap();
    String::from_utf8(output)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn handshake_and_discovery_advertise_only_read_only_tools() {
    let db = Store::open(":memory:").unwrap();
    let list = json!({"jsonrpc":"2.0","id":1,"method":"tools/list"});
    let replies = exchange(
        &db,
        &[
            list.clone(),
            initialize("2025-06-18"),
            list.clone(),
            initialized(),
            json!({"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":2}}),
            json!({"jsonrpc":"2.0","id":0,"method":"ping"}),
            list,
            initialize("invalid"),
        ],
    );
    assert_eq!(replies.len(), 6);
    assert_eq!(replies[0]["error"]["code"], -32002);
    assert_eq!(replies[1]["id"], "init");
    assert_eq!(replies[1]["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(replies[2]["error"]["code"], -32002);
    assert_eq!(replies[3], json!({"jsonrpc":"2.0","id":0,"result":{}}));
    let tools = replies[4]["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 5);
    for tool in tools {
        assert_eq!(tool["annotations"]["readOnlyHint"], true);
        assert_eq!(tool["inputSchema"]["additionalProperties"], false);
        assert!(tool["inputSchema"]["properties"]["action"]["enum"].is_array());
    }
    assert_eq!(replies[5]["error"]["code"], -32600);
}

#[test]
fn notebook_to_document_to_kramdown_on_read_only_connection() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("notes.sqlite");
    let mut db = Store::open(&path).unwrap();
    let ids = db
        .import_text(
            1,
            vec![
                TextFile {
                    name: "章节.md".into(),
                    content: "## 第一章".into(),
                },
                TextFile {
                    name: "小节.md".into(),
                    content: "**示例**".into(),
                },
            ],
        )
        .unwrap();
    db.move_note(ids[1], 2, Some(ids[0]), 1).unwrap();
    let book =
        db.api("/api/notebook/lsNotebooks", &json!({}))["data"]["notebooks"][0]["id"].clone();
    let root = db.document(ids[0], 2).unwrap();
    let child = db.document(ids[1], 3).unwrap();
    let block = child["Children"][0]["ID"].as_str().unwrap();
    let parent = root["ID"].as_str().unwrap();
    let doc = child["ID"].as_str().unwrap();
    let ro = Store::read_only(path).unwrap();
    let replies = exchange(
        &ro,
        &[
            initialize("unknown"),
            initialized(),
            call(1, "notebook", json!({"action":"list"})),
            call(2, "document", json!({"action":"list","notebook":book})),
            call(
                3,
                "document",
                json!({"action":"list","notebook":book,"parentID":parent}),
            ),
            call(4, "document", json!({"action":"get","id":doc})),
            call(
                5,
                "block",
                json!({"action":"get","id":block,"notebook":book}),
            ),
            call(6, "block", json!({"action":"get_kramdown","id":block})),
            call(
                7,
                "block",
                json!({"action":"batch_kramdown","ids":format!("{parent}, {block}")}),
            ),
            call(8, "attr", json!({"action":"get","id":doc})),
        ],
    );
    assert_eq!(replies.len(), 9);
    assert_eq!(replies[0]["result"]["protocolVersion"], "2025-11-25");
    let text = |i: usize| replies[i]["result"]["content"][0]["text"].as_str().unwrap();
    for (i, item) in replies.iter().enumerate().skip(1) {
        assert_eq!(item["result"]["isError"], false, "{item}");
        assert_eq!(item["id"], i);
    }
    assert!(text(1).contains(book.as_str().unwrap()));
    assert!(text(2).contains(parent) && !text(2).contains(doc));
    assert!(text(3).contains(doc) && text(3).contains("/章节/小节"));
    assert!(text(4).contains("**示例**"));
    assert!(text(5).contains("/章节/小节"));
    assert!(text(6).contains("**示例**"));
    assert!(text(7).contains("第一章") && text(7).contains("示例"));
    assert!(text(8).contains("title: 小节"));
    assert_eq!(db.get(ids[1]).unwrap().revision, 3);
}

#[test]
fn unknown_tools_writes_and_arbitrary_routes_are_rejected() {
    let db = Store::open(":memory:").unwrap();
    let note = db.daily(1, "2026-02-01").unwrap();
    let rev = db.get(note).unwrap().revision;
    let id = db.document(note, rev).unwrap()["ID"].clone();
    let replies = exchange(
        &db,
        &[
            initialize("2025-11-25"),
            initialized(),
            call(1, "sql", json!({"stmt":"SELECT 1"})),
            call(2, "block", json!({"action":"delete","id":id})),
            call(
                3,
                "notebook",
                json!({"action":"list","path":"file:///etc/hosts"}),
            ),
            call(
                4,
                "block",
                json!({"action":"get_kramdown","id":id,"notebook":"other"}),
            ),
            json!({"jsonrpc":"2.0","id":5,"method":"resources/read","params":{"uri":"file:///etc/hosts"}}),
            json!({"jsonrpc":"2.0","method":"tools/call","params":{"name":"notebook","arguments":{"action":"list"}}}),
        ],
    );
    assert_eq!(replies.len(), 6);
    assert_eq!(replies[1]["error"]["code"], -32602);
    for item in &replies[2..5] {
        assert_eq!(item["result"]["isError"], true)
    }
    assert_eq!(replies[5]["error"]["code"], -32601);
    assert!(!db.get(note).unwrap().trash);
    assert_eq!(db.get(note).unwrap().revision, rev);
}

#[test]
fn bad_frames_do_not_desynchronize_stdio() {
    let db = Store::open(":memory:").unwrap();
    let mut input = b"{\n".to_vec();
    input.extend_from_slice(&[0xff, b'\n']);
    input.extend(std::iter::repeat_n(b'X', 128 * 1024));
    input.extend_from_slice(b"\n[]\n{\"jsonrpc\":\"2.0\",\"method\":\"ping\",\"id\":8}\r\n");
    let mut output = vec![];
    serve(
        &db,
        BufReader::with_capacity(11, input.as_slice()),
        &mut output,
    )
    .unwrap();
    let lines: Vec<Value> = String::from_utf8(output)
        .unwrap()
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect();
    assert_eq!(lines.len(), 5);
    for (i, code) in [-32700, -32700, -32600, -32600].iter().enumerate() {
        assert_eq!(lines[i]["error"]["code"], *code);
        assert!(lines[i]["id"].is_null());
    }
    assert_eq!(lines[4]["id"], 8);
    assert_eq!(lines[4]["result"], json!({}));
}

#[test]
fn cli_child_speaks_only_json_rpc_and_stops_on_eof() {
    use std::io::Write;
    use std::process::{Command, Stdio};

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("stdio.sqlite");
    let db = Store::open(&path).unwrap();
    db.import_text(1, vec![file("CLI 记录.md", "## 子进程检索")])
        .unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_obobsang-cli"))
        .arg("mcp")
        .arg(&path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    {
        let mut input = child.stdin.take().unwrap();
        for request in [
            initialize("2025-11-25"),
            initialized(),
            json!({"jsonrpc":"2.0","method":"ping","id":1}),
            call(
                2,
                "search",
                json!({"action":"fulltext","query":"子进程","type":"heading"}),
            ),
            call(3, "notebook", json!({"action":"list"})),
        ] {
            writeln!(input, "{request}").unwrap()
        }
    }
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let lines: Vec<Value> = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect();
    assert_eq!(lines.len(), 4);
    assert_eq!(lines[0]["result"]["serverInfo"]["name"], "obobsang");
    assert_eq!(lines[1]["result"], json!({}));
    assert!(
        lines[2]["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("子进程检索")
    );
    assert!(
        lines[3]["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("我的笔记")
    );
}

fn file(name: &str, content: &str) -> TextFile {
    TextFile {
        name: name.into(),
        content: content.into(),
    }
}

#[test]
fn literal_fulltext_scopes_paging_and_method_rejection() {
    let mut db = Store::open(":memory:").unwrap();
    let second = db.add_book("其他").unwrap();
    let books = db.api("/api/notebook/lsNotebooks", &json!({}));
    let book = books["data"]["notebooks"][0]["id"].as_str().unwrap();
    let book2 = books["data"]["notebooks"][1]["id"].as_str().unwrap();
    let ids = db
        .import_text(
            1,
            vec![
                file("目录.md", "普通内容"),
                file("测试.md", "## 星球标题\n\n星球内容"),
                file("回收站.md", "星球废稿"),
            ],
        )
        .unwrap();
    db.move_note(ids[1], 2, Some(ids[0]), 1).unwrap();
    db.trash(ids[2], 2, true).unwrap();
    db.import_text(second, vec![file("分区.md", "星球内容二")])
        .unwrap();
    let responses = exchange(
        &db,
        &[
            initialize("2025-11-25"),
            initialized(),
            call(
                1,
                "search",
                json!({"action":"fulltext","query":"星球","notebook":book,"pageSize":1}),
            ),
            call(
                2,
                "search",
                json!({"action":"fulltext","query":"星球","notebook":book,"pageSize":1,"page":2}),
            ),
            call(
                3,
                "search",
                json!({"action":"fulltext","query":"星球","type":"heading,paragraph","notebook":format!("{book},{book2}"),"method":0}),
            ),
            call(
                4,
                "search",
                json!({"action":"fulltext","query":"星球","type":"codeBlock"}),
            ),
            call(
                5,
                "search",
                json!({"action":"fulltext","query":"SELECT id FROM notes","method":2}),
            ),
            call(6, "search", json!({"action":"semantic","query":"星球"})),
            call(
                7,
                "search",
                json!({"action":"fulltext","query":"星球","notebook":"not-a-book"}),
            ),
            call(
                8,
                "search",
                json!({"action":"fulltext","query":"星球","type":"unsupported"}),
            ),
            call(
                9,
                "search",
                json!({"action":"fulltext","query":"星球","pageSize":129}),
            ),
        ],
    );
    assert_eq!(responses.len(), 10);
    let text = |i: usize| {
        responses[i]["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
    };
    assert!(
        text(1).contains("Found 2 results (page 1/2)") && text(1).contains("[/目录/测试] h"),
        "{}",
        text(1)
    );
    assert!(text(2).contains("星球内容") && !text(2).contains("星球标题"));
    assert!(
        text(3).contains("Found 3 results")
            && text(3).contains("星球内容二")
            && !text(3).contains("废稿")
    );
    assert_eq!(text(4), "No results found.");
    for item in &responses[5..] {
        assert_eq!(item["result"]["isError"], true, "{item}")
    }
}

#[test]
fn literal_fulltext_search_counts_beyond_first_internal_page() {
    let db = Store::open(":memory:").unwrap();
    let docs = (0..80)
        .map(|n| file(&format!("note-{n}.md"), "repeatable value"))
        .collect();
    db.import_text(1, docs).unwrap();
    let responses = exchange(
        &db,
        &[
            initialize("2025-11-25"),
            initialized(),
            call(
                1,
                "search",
                json!({"action":"fulltext","query":"repeatable","page":3}),
            ),
        ],
    );
    let text = responses[1]["result"]["content"][0]["text"]
        .as_str()
        .unwrap();
    assert!(text.contains("Found 80 results (page 3/3)"), "{text}");
    assert_eq!(text.matches("repeatable value").count(), 16);
}
