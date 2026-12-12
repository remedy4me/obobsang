//! Newline-delimited MCP over stdin/stdout. Keep tool selection separate
//! from endpoint names: clients cannot supply arbitrary API paths or SQL.
use crate::{Result, Store};
use rusqlite::params;
use serde_json::{Value, json};
use std::io::{BufRead, Read, Write};

const MAX_LINE: usize = 64 * 1024;
const MAX_TEXT: usize = 8 * 1024 * 1024;
const VERSIONS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

struct Tool {
    name: &'static str,
    description: &'static str,
    actions: &'static [&'static str],
    fields: &'static [&'static str],
}

const TOOLS: &[Tool] = &[
    Tool {
        name: "notebook",
        description: "List local notebooks and their IDs.",
        actions: &["list"],
        fields: &[],
    },
    Tool {
        name: "document",
        description: "List up to 128 direct children by notebook and optional parentID, or get a document's paths and Kramdown by id. Only native SiYuan IDs are addressable.",
        actions: &["list", "get"],
        fields: &["notebook", "parentID", "id"],
    },
    Tool {
        name: "block",
        description: "Get block and document metadata with paths, read Kramdown by id, or batch_kramdown with up to 50 comma-separated ids. Common block types only.",
        actions: &["get", "get_kramdown", "batch_kramdown"],
        fields: &["id", "ids", "notebook"],
    },
    Tool {
        name: "search",
        description: "Literal full-text search for local document titles and text blocks. Type order, pages of 32 by default, 128 maximum. No SQL, regular expressions or remote services.",
        actions: &["fulltext"],
        fields: &[
            "query", "page", "pageSize", "notebook", "type", "method", "orderBy", "groupBy",
        ],
    },
    Tool {
        name: "attr",
        description: "Read attributes for one block by id.",
        actions: &["get"],
        fields: &["id"],
    },
];

impl Tool {
    fn schema(&self) -> Value {
        let mut properties = json!({"action":{"type":"string","enum":self.actions}});
        for field in self.fields {
            properties[*field] = match *field {
                "page" => json!({"type":"integer","default":1}),
                "pageSize" => json!({"type":"integer","maximum":128,"default":32}),
                "method" | "orderBy" | "groupBy" => json!({"type":"integer","enum":[0]}),
                name => json!({"type":"string","description":match name {
                    "query"=>"Literal text, 1 to 1024 UTF-8 bytes",
                    "type"=>"Comma-separated document, heading, paragraph, codeBlock, mathBlock, table, htmlBlock",
                    "notebook" if self.name=="search"=>"Comma-separated notebook IDs",
                    "notebook"=>"Notebook ID returned by notebook.list",
                    "parentID"=>"Parent document ID, or empty for root",
                    "ids"=>"Comma-separated block IDs",
                    _=>"Block or document ID",
                }}),
            };
        }
        let required = if self.name == "search" {
            vec!["action", "query"]
        } else {
            vec!["action"]
        };
        json!({"name":self.name,"description":self.description,
            "inputSchema":{"type":"object","properties":properties,"required":required,"additionalProperties":false},
            "annotations":{"readOnlyHint":true,"destructiveHint":false,"openWorldHint":false}})
    }
}

fn error(id: &Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
}
fn reply(id: &Value, result: Value) -> Value {
    json!({"jsonrpc":"2.0","id":id,"result":result})
}

#[derive(PartialEq)]
enum Phase {
    New,
    Initializing,
    Ready,
}

fn handle(store: &Store, request: &Value, phase: &mut Phase) -> Option<Value> {
    let id = &request["id"];
    let method = request["method"].as_str();
    if request["jsonrpc"] != "2.0"
        || method.is_none()
        || (request.get("id").is_some() && !id.is_string() && !id.is_i64() && !id.is_u64())
    {
        return Some(error(&Value::Null, -32600, "Invalid Request"));
    }
    let params = &request["params"];
    if request.get("id").is_none() {
        if method == Some("notifications/initialized")
            && *phase == Phase::Initializing
            && (params.is_null() || params.is_object())
        {
            *phase = Phase::Ready;
        }
        // Never execute a tool on a notification.
        return None;
    }
    if request.get("params").is_some() && !params.is_object() {
        return Some(error(id, -32602, "Invalid params"));
    }
    Some(match method {
        Some("initialize") => {
            if *phase != Phase::New {
                return Some(error(id, -32600, "Already initialized"));
            }
            let Some(requested) = params["protocolVersion"].as_str() else {
                return Some(error(id, -32602, "Missing protocolVersion"));
            };
            if !params["capabilities"].is_object()
                || !params["clientInfo"]["name"].is_string()
                || !params["clientInfo"]["version"].is_string()
            {
                return Some(error(id, -32602, "Invalid clientInfo or capabilities"));
            }
            *phase = Phase::Initializing;
            let version = if VERSIONS.contains(&requested) {
                requested
            } else {
                VERSIONS[0]
            };
            reply(
                id,
                json!({"protocolVersion":version,"capabilities":{"tools":{"listChanged":false}},
                "serverInfo":{"name":"obobsang","version":env!("CARGO_PKG_VERSION")}}),
            )
        }
        Some("ping") => reply(id, json!({})),
        _ if *phase != Phase::Ready => error(id, -32002, "Server not initialized"),
        Some("tools/list") if !params["cursor"].is_null() => error(id, -32602, "Invalid cursor"),
        Some("tools/list") => reply(
            id,
            json!({"tools":TOOLS.iter().map(Tool::schema).collect::<Vec<_>>()}),
        ),
        Some("tools/call") => {
            let Some(tool) = TOOLS.iter().find(|tool| params["name"] == tool.name) else {
                return Some(error(id, -32602, "Unknown tool"));
            };
            let args = &params["arguments"];
            if !args.is_object() {
                return Some(error(id, -32602, "Expected arguments object"));
            }
            let (text, failed) = match execute(store, tool, args) {
                Ok(text) if text.len() <= MAX_TEXT => (text, false),
                Ok(_) => ("Result exceeds 8 MiB".into(), true),
                Err(msg) => (msg, true),
            };
            reply(
                id,
                json!({"content":[{"type":"text","text":text}],"isError":failed}),
            )
        }
        _ => error(id, -32601, "Method not found"),
    })
}

// One request per line. Drain an oversized record without retaining it so a
// well-formed request on the following line can still be processed.
pub fn serve(store: &Store, mut input: impl BufRead, mut output: impl Write) -> Result<()> {
    let mut phase = Phase::New;
    let mut line = Vec::new();
    loop {
        line.clear();
        let n = input
            .by_ref()
            .take((MAX_LINE + 1) as u64)
            .read_until(b'\n', &mut line)?;
        if n == 0 {
            return Ok(());
        }
        let response = if n > MAX_LINE && !line.ends_with(b"\n") {
            input.skip_until(b'\n')?;
            error(&Value::Null, -32600, "Message exceeds 64 KiB")
        } else {
            match serde_json::from_slice::<Value>(&line) {
                Ok(request) => match handle(store, &request, &mut phase) {
                    Some(v) => v,
                    None => continue,
                },
                Err(_) => error(&Value::Null, -32700, "Parse error"),
            }
        };
        writeln!(output, "{response}")?;
        output.flush()?;
    }
}

type ToolResult<T> = std::result::Result<T, String>;
fn api(store: &Store, path: &str, args: &Value) -> ToolResult<Value> {
    let mut response = store.api(path, args);
    if response["code"] != 0 {
        return Err(response["msg"].as_str().unwrap_or("Read failed").into());
    }
    Ok(response["data"].take())
}

fn field<'a>(v: &'a Value, name: &str) -> &'a str {
    v[name].as_str().unwrap_or_default()
}

fn execute(db: &Store, tool: &Tool, args: &Value) -> ToolResult<String> {
    let action = field(args, "action");
    if !tool.actions.contains(&action) {
        return Err("Unsupported read-only action".into());
    }
    for (name, value) in args.as_object().ok_or("Expected object")? {
        let integer = matches!(
            name.as_str(),
            "page" | "pageSize" | "method" | "orderBy" | "groupBy"
        );
        if (name != "action" && !tool.fields.contains(&name.as_str()))
            || (integer && !value.is_i64())
            || (!integer && !value.is_string())
        {
            return Err("Unknown field or invalid value type".into());
        }
    }
    let notebook = field(args, "notebook");
    let id = field(args, "id");
    let query = json!({"id":id});
    match (tool.name, action) {
        ("search", "fulltext") => search(db, args),
        ("notebook", "list") => {
            let data = api(db, "/api/notebook/lsNotebooks", &json!({}))?;
            let rows = data["notebooks"]
                .as_array()
                .ok_or("Invalid notebook data")?;
            let mut out = format!("Notebooks ({}):\n\n", rows.len());
            for row in rows {
                out.push_str(&format!(
                    "- {} (id: {}, icon: {}, closed: {})\n",
                    field(row, "name"),
                    field(row, "id"),
                    field(row, "icon"),
                    row["closed"]
                ));
            }
            Ok(out)
        }
        ("document", "list") => {
            if notebook.is_empty() {
                return Err("notebook is required".into());
            }
            let parent = field(args, "parentID");
            let hpath = if parent.is_empty() {
                "/".to_owned()
            } else {
                let body = json!({"id":parent});
                let meta = api(db, "/api/block/getBlockInfo", &body)?;
                if meta["rootID"] != parent || meta["box"] != notebook {
                    return Err("Invalid parentID for notebook".into());
                }
                api(db, "/api/filetree/getHPathByID", &body)?
                    .as_str()
                    .ok_or("Missing hPath")?
                    .to_owned()
            };
            documents(db, notebook, parent, &hpath)
                .map_err(|_| "Cannot list documents for this notebook".into())
        }
        ("block", "batch_kramdown") => {
            let ids: Vec<_> = field(args, "ids").split(',').map(str::trim).collect();
            if ids.len() > 50 || ids.iter().any(|s| s.is_empty()) {
                return Err("Supply 1-50 comma-separated ids".into());
            }
            if !notebook.is_empty() {
                for id in &ids {
                    check_owner(db, &json!({"id":id}), notebook)?;
                }
            }
            let found = api(db, "/api/block/getBlockKramdowns", &json!({"ids":ids}))?;
            let mut out = String::new();
            for key in ids {
                let text = found[key].as_str().ok_or("Missing block")?;
                if out.len() + text.len() > MAX_TEXT {
                    return Err("Result exceeds 8 MiB".into());
                }
                out.push_str(&format!("--- {key} ---\n{text}\n\n"));
            }
            Ok(out)
        }
        _ if id.is_empty() => Err("id is required".into()),
        ("attr", "get") => {
            let attrs = api(db, "/api/attr/getBlockAttrs", &query)?;
            let fields = attrs
                .as_object()
                .filter(|attrs| !attrs.is_empty())
                .ok_or("block not found")?;
            let mut out = format!("Attributes for {id}:\n\n");
            for (name, value) in fields {
                out.push_str(&format!(
                    "- {name}: {}\n",
                    value.as_str().unwrap_or_default()
                ));
            }
            Ok(out)
        }
        ("block", "get_kramdown") => {
            if !notebook.is_empty() {
                check_owner(db, &query, notebook)?;
            }
            Ok(field(&api(db, "/api/block/getBlockKramdown", &query)?, "kramdown").into())
        }
        ("block" | "document", "get") => {
            let meta = check_owner(db, &query, notebook)?;
            let hpath = api(db, "/api/filetree/getHPathByID", &query)?;
            let mut out = format!(
                "ID: {id}\nRootID: {}\nTitle: {}\nHPath: {}\nBox: {}\nPath: {}",
                field(&meta, "rootID"),
                field(&meta, "rootTitle"),
                hpath.as_str().unwrap_or_default(),
                field(&meta, "box"),
                field(&meta, "path")
            );
            if tool.name == "document" {
                if meta["rootID"] != id {
                    return Err("Expected document ID".into());
                }
                out.push_str("\nMarkdown: ");
                out.push_str(field(
                    &api(db, "/api/block/getBlockKramdown", &query)?,
                    "kramdown",
                ));
            }
            Ok(out)
        }
        _ => Err("Unsupported action".into()),
    }
}

fn check_owner(db: &Store, query: &Value, notebook: &str) -> ToolResult<Value> {
    let meta = api(db, "/api/block/getBlockInfo", query)?;
    if !notebook.is_empty() && meta["box"] != notebook {
        return Err("Notebook mismatch".into());
    }
    Ok(meta)
}

// The API exposes block metadata but not discovery of document IDs. This
// fixed, parameterized query lists only direct children and never assigns IDs.
fn documents(db: &Store, notebook: &str, parent: &str, hpath: &str) -> Result<String> {
    let book: i64 = db.0.query_row(
        "SELECT id FROM books WHERE coalesce(source_path,'local-'||id)=?",
        [notebook],
        |row| row.get(0),
    )?;
    let mut stmt=db.0.prepare(
        "SELECT n.title,json_extract(ltrim(n.structure,char(65279)),'$.ID')
         FROM notes n LEFT JOIN notes p ON n.parent=p.id AND p.trash=0
         WHERE n.book=?1 AND n.trash=0
           AND ((?2='' AND p.id IS NULL) OR (?2!='' AND json_extract(ltrim(p.structure,char(65279)),'$.ID')=?2))
         ORDER BY n.position,n.id LIMIT 129")?;
    let mut rows = stmt.query(params![book, parent])?;
    let mut out = format!("Documents in {notebook} (hPath: {hpath}):\n\n");
    let mut count = 0;
    while let Some(row) = rows.next()? {
        if count == 128 {
            out.push_str("Truncated after 128 direct children.\n");
            break;
        }
        let title: String = row.get(0)?;
        let id: Option<String> = row.get(1)?;
        out.push_str(&format!(
            "- {title} (id: {}, hPath: {}/{title})\n",
            id.as_deref().unwrap_or("unassigned"),
            hpath.trim_end_matches('/')
        ));
        count += 1;
    }
    Ok(out)
}

// Public search names, internal AST types and SiYuan block abbreviations.
const TYPES: &[(&str, &str, &str)] = &[
    ("document", "NodeDocument", "d"),
    ("heading", "NodeHeading", "h"),
    ("paragraph", "NodeParagraph", "p"),
    ("codeBlock", "NodeCodeBlock", "c"),
    ("mathBlock", "NodeMathBlock", "m"),
    ("table", "NodeTable", "t"),
    ("htmlBlock", "NodeHTMLBlock", "html"),
];

fn split(value: &str) -> impl Iterator<Item = &str> {
    value.split(',').map(str::trim).filter(|s| !s.is_empty())
}

fn search(db: &Store, args: &Value) -> ToolResult<String> {
    let query = field(args, "query").trim();
    if query.is_empty() || query.len() > 1024 || query.contains('\0') {
        return Err("query must contain 1-1024 UTF-8 bytes".into());
    }
    if ["method", "orderBy", "groupBy"]
        .iter()
        .any(|k| args[*k].as_i64().unwrap_or(0) != 0)
    {
        return Err("Only method=0, orderBy=0 and groupBy=0 are supported".into());
    }
    let page = args["page"].as_i64().unwrap_or(1).max(1);
    let size = args["pageSize"].as_i64().filter(|n| *n > 0).unwrap_or(32);
    if size > 128 {
        return Err("pageSize must not exceed 128".into());
    }
    let mut types = Vec::new();
    for name in split(field(args, "type")) {
        let index = TYPES
            .iter()
            .position(|(ty, _, _)| name.eq_ignore_ascii_case(ty))
            .ok_or("Unsupported block type")?;
        if !types.contains(&index) {
            types.push(index)
        }
    }
    // Count and render from one snapshot, even if a desktop window moves a
    // document while the client requests a page.
    let _snapshot =
        db.0.unchecked_transaction()
            .map_err(|_| "Cannot start search")?;
    let mut books = Vec::new();
    for source in split(field(args, "notebook")) {
        if books.len() >= 128 {
            return Err("Too many notebook filters".into());
        }
        let id: i64 =
            db.0.query_row(
                "SELECT id FROM books WHERE coalesce(source_path,'local-'||id)=?",
                [source],
                |r| r.get(0),
            )
            .map_err(|_| "Notebook not found")?;
        if !books.contains(&Some(id)) {
            books.push(Some(id))
        }
    }
    if books.is_empty() {
        if !field(args, "notebook").trim().is_empty() {
            return Err("Invalid notebook filter".into());
        }
        books.push(None)
    }
    let kind = if types.len() == 1 {
        TYPES[types[0]].1
    } else {
        ""
    };
    let mut results = vec![];
    let mut calls = 0;
    for book in books {
        let mut cursor = None;
        loop {
            // Do not report partial counts for requests that would require
            // unbounded work. Each search page decodes at most 64 documents.
            if calls >= 256 {
                return Err("Too many matches. Narrow the query or filter by notebook.".into());
            }
            calls += 1;
            let matches = db
                .search(book, query, kind, "", cursor)
                .map_err(|_| "Local search failed")?;
            for hit in matches.hits {
                let Some(index) = TYPES.iter().position(|(_, ty, _)| *ty == hit.kind) else {
                    continue;
                };
                if !types.is_empty() && !types.contains(&index) {
                    continue;
                }
                let snippet = format!("{}{}{}", hit.before, hit.matched, hit.after)
                    .chars()
                    .take(200)
                    .collect::<String>();
                results.push((index, hit.id, hit.block, snippet));
            }
            cursor = matches.next;
            if cursor.is_none() {
                break;
            }
        }
    }
    if results.is_empty() {
        return Ok("No results found.".into());
    }
    results.sort_by_key(|row| row.0);
    let mut out = format!(
        "Found {} results (page {}/{}):\n\n",
        results.len(),
        page,
        results.len().div_ceil(size as usize)
    );
    let offset = (page - 1).saturating_mul(size);
    let mut ancestors=db.0.prepare("WITH RECURSIVE path(id,title,parent,depth) AS (
        SELECT id,title,parent,1 FROM notes WHERE id=? AND trash=0
        UNION ALL SELECT n.id,n.title,n.parent,path.depth+1 FROM notes n JOIN path ON n.id=path.parent
          WHERE n.trash=0 AND path.depth<129
        ) SELECT title FROM path ORDER BY depth DESC").map_err(|_|"Cannot prepare path query")?;
    for (index, note, block, text) in results
        .into_iter()
        .skip(usize::try_from(offset).unwrap_or(usize::MAX))
        .take(size as usize)
    {
        let parts = ancestors
            .query_map([note], |row| row.get::<_, String>(0))
            .and_then(|rows| rows.collect::<rusqlite::Result<Vec<_>>>())
            .map_err(|_| "Cannot read document path")?;
        if parts.len() > 128 {
            return Err("Document path too deep".into());
        }
        let path = parts.join("/");
        let id = if block.is_empty() {
            "unassigned"
        } else {
            &block
        };
        out.push_str(&format!(
            "- [/{path}] {}\n  {text}\n  id: {id}\n\n",
            TYPES[index].2
        ));
        if out.len() > MAX_TEXT {
            return Err("Result exceeds 8 MiB".into());
        }
    }
    Ok(out)
}
