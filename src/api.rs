//! Read-only subset of the SiYuan JSON API. Never materialize missing
//! document trees: the same routes are used with read-only SQLite handles.
use crate::{Error, Result, Store, markdown};
use rusqlite::{Connection, OptionalExtension};
use serde_json::{Value, json};
use std::sync::LazyLock;

mod address;
mod attr;
mod av;
mod bookmarks;
mod children;
mod counts;
mod daily;
mod docs;
mod dom;
mod files;
pub(crate) mod fulltext;
mod heading;
mod inspect;
mod labels;
mod listing;
mod navigation;
mod notebook;
mod order;
mod outline;
mod page;
mod paths;
mod recent;
pub mod refs;
pub mod renderer;
mod search_docs;
mod sql;
pub use sql::SqlPage;
mod tags;
mod target;
mod tree;
pub mod write;
pub(crate) use av::sort_av_rows;
pub(crate) use counts::document_stat;
pub use outline::heading_numbers;
pub(crate) use tags::{natural_labels, natural_values};

const BOOKS: &str = "/api/notebook/lsNotebooks";
const EXISTS: &str = "/api/block/checkBlockExist";
const EXIST_MANY: &str = "/api/block/checkBlocksExist";
const BLOCK: &str = "/api/block/getBlockInfo";
const ATTR: &str = "/api/attr/getBlockAttrs";
const PATH: &str = "/api/filetree/getPathByID";
const HPATH: &str = "/api/filetree/getHPathByID";
const FULL: &str = "/api/filetree/getFullHPathByID";
const MD: &str = "/api/block/getBlockKramdown";
const MD_MANY: &str = "/api/block/getBlockKramdowns";
const INVALID_ID: Error = Error::Invalid("invalid ID argument");
const NOT_FOUND: Error = Error::Invalid("block not found");

impl Store {
    pub fn api(&self, path: &str, body: &Value) -> Value {
        if path == "/api/query/sql" {
            return sql::response(self, body);
        }
        // The desktop process may be saving or moving notes while the CLI
        // traverses their ancestors. Pin the whole request to one snapshot.
        let result = self
            .0
            .unchecked_transaction()
            .map_err(Error::from)
            .and_then(|tx| match path {
                "/api/graph/getGraph" | "/api/graph/getLocalGraph" => self.2.graph(&tx, path, body),
                "/api/ref/getBacklinkDoc"
                | "/api/ref/getBackmentionDoc"
                | "/api/ref/getGlobalBacklinkContexts" => self.2.contexts(&tx, path, body),
                "/api/ref/getBacklinkDatabases"
                | "/api/ref/getBacklink2"
                | "/api/ref/getGlobalBacklinks" => self.2.backlinks(&tx, path, body),
                "/api/search/searchRefBlock" => self.2.ref_search(&tx, body),
                "/api/search/fullTextSearchBlock" => {
                    self.2.query(&tx, body, None, &Default::default())
                }
                "/api/search/searchTag" => self.2.labels(&tx, required_string(body, "k")?),
                "/api/search/listInvalidBlockRefs" => self.2.invalid_refs(&tx, body),
                _ => route(&tx, path, body),
            });
        match result {
            Ok(data) => json!({"code":0,"msg":"","data":data}),
            Err(Error::Api { code, msg, data }) => json!({"code":code,"msg":msg,"data":data}),
            Err(error) => {
                let msg = match error {
                    Error::Invalid(msg) => msg.to_owned(),
                    _ => "数据库读取失败".into(),
                };
                json!({"code":-1,"msg":msg,"data":null})
            }
        }
    }
}

pub(crate) fn valid(id: &str) -> bool {
    let b = id.as_bytes();
    b.len() == 22
        && b[14] == b'-'
        && b[..14].iter().all(u8::is_ascii_digit)
        && b[15..]
            .iter()
            .all(|c| c.is_ascii_digit() || c.is_ascii_lowercase())
}

fn required<'a>(body: &'a Value, key: &str) -> Result<&'a Value> {
    match body.get(key) {
        Some(v) if !v.is_null() => Ok(v),
        other => Err(Error::Api {
            code: -1,
            msg: format!(
                "Field [{key}] {}",
                if other.is_some() {
                    "must not be null"
                } else {
                    "is required"
                }
            ),
            data: Value::Null,
        }),
    }
}

fn type_error(v: &Value, expected: &str) -> String {
    let actual = match v {
        Value::Bool(_) => "bool",
        Value::Number(n) if expected == "int" => &format!("number {n}"),
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
        Value::Null => "null",
    };
    format!("json: cannot unmarshal {actual} into Go value of type {expected}")
}

fn bad_type(field: &str, v: &Value, expected: &str) -> Error {
    Error::Api {
        code: -1,
        msg: format!(
            "Field [{field}] has an invalid type: {}",
            type_error(v, expected)
        ),
        data: Value::Null,
    }
}

fn string_array<'a>(body: &'a Value, key: &str, mandatory: bool) -> Result<Vec<&'a str>> {
    let input = if mandatory {
        required(body, key)?
    } else {
        &body[key]
    };
    if input.is_null() {
        return Ok(Vec::new());
    }
    let values = input
        .as_array()
        .ok_or_else(|| bad_type(key, input, "[]json.RawMessage"))?;
    if values.len() > 500 {
        return Err(Error::Invalid("请求的条目数量过多"));
    }
    values
        .iter()
        .enumerate()
        .map(|(i, v)| {
            v.as_str().ok_or_else(|| {
                let prefix = format!("Field [{key}] has an invalid type: ");
                let detail = if v.is_null() {
                    "value must not be null".into()
                } else {
                    type_error(v, "string")
                };
                Error::Api {
                    code: -1,
                    msg: format!("{prefix}element [{i}]: {detail}"),
                    data: Value::Null,
                }
            })
        })
        .collect()
}

fn optional_bool(body: &Value, field: &str) -> Result<bool> {
    match &body[field] {
        Value::Null => Ok(false),
        Value::Bool(v) => Ok(*v),
        v => Err(bad_type(field, v, "bool")),
    }
}

fn required_string<'a>(body: &'a Value, key: &str) -> Result<&'a str> {
    let value = required(body, key)?;
    value.as_str().ok_or_else(|| bad_type(key, value, "string"))
}

// Match Lute's numeric quote entities for HTML-escaped output fields.
fn escape(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for c in name.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&#34;"),
            '\'' => out.push_str("&#39;"),
            '\r' => out.push_str("&#13;"),
            _ => out.push(c),
        }
    }
    out
}

fn snippet_style(node: &Value) -> Option<String> {
    static SIZE: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new("font-size:.*?;").unwrap());
    let css = crate::attributes::decode(node["Properties"]["style"].as_str()?);
    let lower = css.to_ascii_lowercase();
    // HTML snippets must not initiate requests from untrusted documents.
    if css.is_empty()
        || ["url", "image(", "image-set", "expression", "@", "/*", "\\"]
            .iter()
            .any(|k| lower.contains(k))
    {
        return None;
    }
    Some(SIZE.replace_all(&css, "font-size: inherit;").into_owned())
}

fn safe_link(decoded: &str) -> bool {
    if decoded.chars().any(char::is_control) {
        return false;
    }
    decoded.split_once(':').is_none_or(|(scheme, _)| {
        matches!(
            scheme.trim().to_ascii_lowercase().as_str(),
            "http" | "https" | "siyuan" | "mailto"
        )
    })
}

fn route(db: &Connection, path: &str, body: &Value) -> Result<Value> {
    if !body.is_object() {
        return Err(Error::Invalid("请求必须为 JSON 对象"));
    }
    match path {
        "/api/asset/getDocAssets"
        | "/api/asset/getDocImageAssets"
        | "/api/asset/getDocPreviewImages"
        | "/api/asset/getAssetCleanupIgnore"
        | "/api/asset/getUnusedAssets"
        | "/api/asset/getMissingAssets"
        | "/api/asset/findAssetReferences"
        | "/api/asset/getFileAnnotation"
        | "/api/asset/getImageOCRText"
        | "/api/asset/statAsset"
        | "/api/search/searchAsset"
        | "/api/search/searchTemplate"
        | "/api/template/getDocSaveAsTemplateInfo" => return files::query(db, path, body),
        "/api/search/getEmbedBlock" | "/api/search/searchEmbedBlock" => {
            return sql::embed::query(db, path, body);
        }
        BOOKS => return notebooks(db, body),
        "/api/filetree/getDocCreateTarget"
        | "/api/filetree/getDocCreateSavePath"
        | "/api/filetree/getRefCreateSavePath"
        | "/api/filetree/getShorthandSavePath"
        | "/api/filetree/planDocCreate" => return target::query(db, path, body),
        "/api/block/checkBlockRef"
        | "/api/block/getDOMText"
        | "/api/block/getRefIDsByFileAnnotationID"
        | "/api/block/getOrderedListContinueStart" => return inspect::query(db, path, body),
        "/api/block/getHeadingChildrenDOM"
        | "/api/block/getHeadingFoldTransaction"
        | "/api/block/getHeadingDeleteTransaction"
        | "/api/block/getHeadingInsertTransaction"
        | "/api/block/getHeadingLevelTransaction"
        | "/api/block/getDocHeadingLevelTransaction" => return heading::query(db, path, body),
        route if route.starts_with("/api/av/") => return av::query(db, &route[8..], body),
        "/api/filetree/getDoc" => return page::query(db, body),
        "/api/block/getBlockDOM"
        | "/api/block/getBlockDOMs"
        | "/api/block/getBlockDOMWithEmbed"
        | "/api/block/getBlockDOMsWithEmbed"
        | "/api/lute/spinBlockDOM" => {
            return dom::query(db, path, body);
        }
        "/api/attr/batchGetBlockAttrs" => return attr::batch(db, body),
        "/api/notebook/getNotebookConf" | "/api/notebook/getNotebookInfo" => {
            return notebook::query(db, path, body);
        }
        "/api/filetree/resolveDocPath" => return address::resolve(db, body),
        "/api/filetree/getDailyNoteInfo" => return daily::info(db, body),
        "/api/filetree/getPinnedDocs" => return listing::pinned(db),
        "/api/filetree/searchDocs" => return search_docs::query(db, body),
        "/api/filetree/listDocsByPath"
        | "/api/filetree/listDocTreeRange"
        | "/api/filetree/locateDocTreeItem" => return listing::query(db, path, body),
        "/api/filetree/listDocTree" => return tree::list(db, body),
        "/api/bookmark/getBookmark" => return bookmarks::get(db, body),
        "/api/attr/getBookmarkLabels" => return bookmarks::labels(db, body),
        "/api/outline/getDocOutline" | "/api/outline/getDocHeadingNumbers" => {
            return outline::query(db, path, body);
        }
        "/api/tag/getTag" => return tags::get(db, body),
        "/api/block/getRecentUpdatedBlocks" => return recent::query(db),
        "/api/block/getRefIDs" => return refs::ids(db, body),
        "/api/block/getRefText" => return refs::text(db, body),
        "/api/block/getBlockDefIDsByRefText" => return labels::query(db, body),
        "/api/filetree/getHPathByPath"
        | "/api/filetree/getHPathsByPaths"
        | "/api/filetree/getIDsByHPath"
        | "/api/filetree/getDocPaths" => return paths::query(db, path, body),
        "/api/block/getBlockTreeInfos"
        | "/api/block/getBlockRelevantIDs"
        | "/api/block/getBlockBreadcrumb"
        | "/api/block/getBlockBreadcrumbChildren" => return navigation::query(db, path, body),
        "/api/block/getBlockIndex"
        | "/api/block/getBlocksIndexes"
        | "/api/block/getDocBlocksOrders"
        | "/api/block/getBlockSiblingID"
        | "/api/block/getHeadingChildrenIDs" => return order::query(db, path, body),
        "/api/block/getChildBlocks"
        | "/api/block/getTailChildBlocks"
        | "/api/block/getUnfoldedParentID"
        | "/api/block/checkBlockFold" => return children::query(db, path, body),
        "/api/block/getDocInfo" | "/api/block/getDocsInfo" | "/api/block/getDocTitle" => {
            return docs::query(db, path, body);
        }
        "/api/block/getContentWordCount"
        | "/api/block/getBlocksWordCount"
        | "/api/block/getTreeStat" => return counts::query(db, path, body),
        FULL if body["id"].is_null() => return Ok(Value::Null),
        BLOCK | PATH | HPATH | FULL | ATTR | EXISTS | EXIST_MANY | MD | MD_MANY => (),
        _ => return Err(Error::Invalid("暂不支持此接口")),
    }
    if matches!(path, MD | MD_MANY) {
        match body.get("mode").and_then(Value::as_str) {
            Some("md") => (),
            None if body.get("mode").is_none() => (),
            Some("textmark") => return Err(Error::Invalid("暂不支持 textmark 模式")),
            _ => return Err(Error::Invalid("Invalid mode")),
        }
    }
    if matches!(path, EXIST_MANY | MD_MANY) {
        let ids = body
            .get("ids")
            .ok_or(Error::Invalid("Field [ids] is required"))?
            .as_array()
            .ok_or(Error::Invalid("Field [ids] should be of type [Array]"))?;
        if ids.len() > 500 || (path == MD_MANY && ids.len() > 50) {
            return Err(Error::Invalid("请求的块数量过多"));
        }
        let mut data = serde_json::Map::new();
        let mut size = 0;
        for value in ids {
            let Some(id) = value.as_str().filter(|id| valid(id)) else {
                if path == EXIST_MANY {
                    continue;
                }
                return Err(INVALID_ID);
            };
            if data.contains_key(id) {
                continue;
            }
            let result = if path == EXIST_MANY {
                json!(exists(db, id)?)
            } else {
                let doc = load(db, id)?.ok_or(NOT_FOUND)?;
                let text = kramdown(doc.find(id)?)?;
                size += text.len();
                if size > 32 * 1024 * 1024 {
                    return Err(Error::Invalid("返回内容过大"));
                }
                Value::String(text)
            };
            data.insert(id.to_owned(), result);
        }
        return Ok(Value::Object(data));
    }
    let id = body
        .get("id")
        .ok_or(Error::Invalid("Field [id] is required"))?
        .as_str()
        .ok_or(Error::Invalid("Field [id] should be of type [String]"))?;
    let id = if matches!(path, BLOCK | PATH) {
        id.trim()
    } else {
        id
    };
    if id.is_empty() {
        return Err(Error::Invalid("Field [id] must not be empty"));
    }
    if path == EXISTS {
        return Ok(json!(valid(id) && exists(db, id)?));
    }
    if !valid(id) {
        return Err(INVALID_ID);
    }
    let Some(doc) = load(db, id)? else {
        return match path {
            ATTR => Ok(json!({})),
            PATH | HPATH | FULL => Err(Error::Invalid("tree not found")),
            _ => Err(NOT_FOUND),
        };
    };
    let node = doc.find(id)?;
    match path {
        ATTR => Ok(attr::decoded(node)),
        MD => Ok(json!({"id":id,"kramdown":kramdown(node)?})),
        HPATH | FULL => {
            let prefix = if path == FULL { &doc.book_name } else { "" };
            Ok(json!(format!("{prefix}{}", doc.path(db, true)?)))
        }
        PATH => Ok(json!({"path":doc.path(db,false)?,"notebook":doc.book})),
        BLOCK => {
            let attrs = &doc.root["Properties"];
            Ok(json!({
                "box":doc.book, "path":doc.path(db,false)?,
                "rootID":doc.root["ID"],"rootChildID":doc.root["ID"],
                "rootTitle":doc.title, "rootTitleEmpty":attrs["custom-sy-title-empty"]=="true",
                "rootIcon":attrs["icon"].as_str().unwrap_or_default()
            }))
        }
        _ => Err(Error::Invalid("暂不支持此接口")),
    }
}

fn notebooks(db: &Connection, body: &Value) -> Result<Value> {
    match &body["flashcard"] {
        Value::Null | Value::Bool(false) => (),
        Value::Bool(true) => return Err(Error::Invalid("暂不支持闪卡计数")),
        _ => {
            return Err(Error::Invalid(
                "Field [flashcard] should be of type [Boolean]",
            ));
        }
    }
    let mut stmt = db.prepare(
        "SELECT coalesce(b.source_path,'local-'||b.id),b.name,coalesce(r.edited,r.data),b.sort,b.closed
      FROM available_books b LEFT JOIN resources r ON b.workspace=r.workspace
      AND r.path=b.source_path||'/.siyuan/conf.json' ORDER BY b.workspace,CASE WHEN b.workspace IS NOT NULL THEN b.source_path END DESC,b.id",
    )?;
    let mut rows = stmt.query([])?;
    let mut books = vec![];
    while let Some(row) = rows.next()? {
        let id: String = row.get(0)?;
        let name: String = row.get(1)?;
        let conf: Value = match row.get::<_, Option<Vec<u8>>>(2)? {
            Some(bytes) => {
                serde_json::from_slice(&bytes).map_err(|_| Error::Invalid("笔记本配置无效"))?
            }
            None => json!({"sort":row.get::<_,i64>(3)?,"closed":row.get::<_,bool>(4)?}),
        };
        // The reference kernel reports zero counters unless flashcard or
        // notebook-as-document mode is explicitly enabled.
        books.push(json!({
            "id":id,"name":name,"icon":conf["icon"].as_str().unwrap_or_default(),
            "sort":conf["sort"].as_i64().unwrap_or(0),"sortMode":conf["sortMode"].as_i64().unwrap_or(15),
            "closed":conf["closed"].as_bool().unwrap_or(false),"encrypted":false,"unlocked":false,
            "subFileCount":0,"newFlashcardCount":0,"dueFlashcardCount":0,"flashcardCount":0
        }));
    }
    books.sort_by_key(|n| n["sort"].as_i64());
    Ok(json!({"notebooks":books,"boxDocEnabled":false}))
}

fn exists(db: &Connection, id: &str) -> Result<bool> {
    Ok(db.prepare_cached("SELECT 1 FROM source_blocks s JOIN notes n ON n.id=s.note WHERE s.block=? AND n.trash=0")?.exists([id])?)
}

struct Document {
    root: Value,
    title: String,
    book: String,
    book_name: String,
    parent: Option<i64>,
}

fn load(db: &Connection, id: &str) -> Result<Option<Document>> {
    let mut stmt = db.prepare_cached(
        "SELECT n.structure,n.title,coalesce(b.source_path,'local-'||b.id),b.name,n.parent
       FROM source_blocks s JOIN notes n ON n.id=s.note JOIN books b ON b.id=n.book
       WHERE s.block=? AND n.trash=0 LIMIT 2",
    )?;
    let mut rows = stmt.query([id])?;
    let Some(row) = rows.next()? else {
        return Ok(None);
    };
    let raw: String = row.get(0)?;
    let root: Value = serde_json::from_str(raw.trim_start_matches('\u{feff}'))
        .map_err(|_| Error::Invalid("文档结构无效"))?;
    let mut doc = Document {
        root,
        title: row.get(1)?,
        book: row.get(2)?,
        book_name: row.get(3)?,
        parent: row.get(4)?,
    };
    if rows.next()?.is_some() {
        return Err(Error::Invalid("存在重复块 ID"));
    }
    if doc.root.get("DocumentTitle").is_some() {
        crate::siyuan::write_title(&mut doc.root, &doc.title)?;
    }
    Ok(Some(doc))
}

impl Document {
    fn find(&self, id: &str) -> Result<&Value> {
        let mut stack = vec![&self.root];
        let mut found = None;
        while let Some(node) = stack.pop() {
            if node["ID"] == id && found.replace(node).is_some() {
                return Err(Error::Invalid("存在重复块 ID"));
            }
            if let Some(nodes) = node["Children"].as_array() {
                stack.extend(nodes)
            }
        }
        found.ok_or(NOT_FOUND)
    }

    fn path(&self, db: &Connection, human: bool) -> Result<String> {
        let mut parts = vec![if human {
            self.title.clone()
        } else {
            format!("{}.sy", self.root["ID"].as_str().ok_or(INVALID_ID)?)
        }];
        let mut next = self.parent;
        let mut stmt=db.prepare_cached("SELECT parent,title,json_extract(ltrim(structure,char(65279)),'$.ID') FROM notes WHERE id=? AND trash=0")?;
        while let Some(id) = next {
            if parts.len() > 128 {
                return Err(Error::Invalid("文档路径过深或存在循环"));
            }
            let parent = stmt
                .query_row([id], |r| {
                    Ok((
                        r.get(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, Option<String>>(2)?,
                    ))
                })
                .optional()?;
            let Some((ancestor, title, source)) = parent else {
                break;
            };
            parts.push(if human {
                title
            } else {
                source.ok_or(Error::Invalid("父文档尚未生成原生 ID"))?
            });
            next = ancestor;
        }
        parts.reverse();
        Ok(format!("/{}", parts.join("/")))
    }
}

fn properties(node: &Value) -> Value {
    let mut fields = serde_json::Map::new();
    if let Some(attrs) = node["Properties"].as_object() {
        for (key, value) in attrs {
            if value.is_string() {
                fields.insert(key.to_owned(), value.clone());
            }
        }
    }
    if let Some(id) = node["ID"].as_str() {
        fields.insert("id".into(), json!(id));
    }
    Value::Object(fields)
}

fn ial(node: &Value) -> String {
    let mut attrs = properties(node);
    let mut fields = vec![];
    for key in ["id", "updated", "type", "title"] {
        if let Some(value) = attrs[key].take().as_str() {
            fields.push((key.to_owned(), value.to_owned()))
        }
    }
    if let Some(map) = attrs.as_object() {
        for (key, value) in map {
            if let Some(text) = value.as_str() {
                fields.push((key.to_owned(), text.to_owned()))
            }
        }
    }
    if fields.is_empty() {
        return String::new();
    }
    let mut out = String::from("{:");
    for (key, value) in fields {
        out.push_str(&format!(
            " {key}=\"{}\"",
            value.replace('"', "&quot;").replace('\n', "&#10;")
        ));
    }
    out.push('}');
    out
}

fn kramdown(node: &Value) -> Result<String> {
    let children = node["Children"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let mut text = match node["Type"].as_str().unwrap_or_default() {
        "NodeDocument" => children
            .iter()
            .map(kramdown)
            .collect::<Result<Vec<_>>>()?
            .join("\n\n"),
        "NodeParagraph" | "NodeHeading" => {
            let mut text = String::new();
            if node["Type"] == "NodeHeading" {
                text.push_str(
                    &"#".repeat(node["HeadingLevel"].as_u64().unwrap_or(1).clamp(1, 6) as usize),
                );
                text.push(' ');
            }
            for inline in children {
                if let Some(target) = inline["TextMarkBlockRefID"].as_str() {
                    let quote = if inline["TextMarkBlockRefSubtype"] == "d" {
                        '\''
                    } else {
                        '"'
                    };
                    let label = inline["TextMarkTextContent"]
                        .as_str()
                        .unwrap_or_default()
                        .replace(quote, &format!("\\{quote}"));
                    text.push_str(&format!("(({target} {quote}{label}{quote}))"));
                } else {
                    text.push_str(&markdown::render(inline));
                }
            }
            text
        }
        "NodeBlockquote" => {
            let body = children
                .iter()
                .filter(|n| n["Type"] != "NodeBlockquoteMarker")
                .map(kramdown)
                .collect::<Result<Vec<_>>>()?
                .join("\n\n");
            format!("> {}\n>", body.replace('\n', "\n> "))
        }
        "NodeList" => children
            .iter()
            .map(kramdown)
            .collect::<Result<Vec<_>>>()?
            .join("\n"),
        "NodeListItem" => {
            let data = &node["ListData"];
            let prefix = if data["Typ"] == 1 {
                format!("{}. ", data["Num"].as_u64().unwrap_or(1))
            } else {
                "- ".into()
            };
            let indent = " ".repeat(prefix.len());
            let mut body = vec![];
            let check = markdown::task_prefix(node, false, 'X');
            for child in children {
                if child["Type"] != "NodeTaskListItemMarker" {
                    body.push(kramdown(child)?)
                }
            }
            let content = body.join("\n").replace('\n', &format!("\n{indent}"));
            return Ok(format!("{prefix}{}{check}{content}", ial(node)));
        }
        "NodeCodeBlock" | "NodeMathBlock" | "NodeThematicBreak" | "NodeTable" => {
            markdown::render(node)
        }
        _ => return Err(Error::Invalid("暂不支持此类型的 Kramdown 转换")),
    };
    let attrs = ial(node);
    if !attrs.is_empty() {
        if !text.is_empty() {
            text.push_str(if node["Type"] == "NodeDocument" {
                "\n\n"
            } else {
                "\n"
            })
        }
        text.push_str(&attrs)
    }
    Ok(text)
}
