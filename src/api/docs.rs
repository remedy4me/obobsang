//! Read-only SiYuan document metadata, title and backlink projections.
use super::{Document, INVALID_ID, NOT_FOUND, load, properties, valid};
use crate::{Error, Result, rich_title, siyuan};
use base64::{Engine, engine::general_purpose::STANDARD};
use rusqlite::{Connection, OptionalExtension};
use serde::{Serialize, Serializer, ser::SerializeMap};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

// Go encoding/json escapes HTML characters and JavaScript line separators.
// Callers use structs (not maps) for fields with a contractual order.
fn go_json(value: &impl Serialize) -> Result<String> {
    Ok(serde_json::to_string(value)
        .map_err(|_| Error::Invalid("无法编码文档版本"))?
        .replace('&', r"\u0026")
        .replace('<', r"\u003c")
        .replace('>', r"\u003e")
        .replace('\u{2028}', r"\u2028")
        .replace('\u{2029}', r"\u2029"))
}

pub(super) fn revision(data: &impl Serialize) -> Result<String> {
    use std::fmt::Write;
    let mut hash = String::from("1:");
    for byte in Sha256::digest(go_json(data)?) {
        write!(&mut hash, "{byte:02x}").unwrap();
    }
    Ok(hash)
}

// Lute rebuilds a title source through ast.Node: fields use declaration
// order, zero values disappear and dynamic anchor cache text is excluded.
struct Inline<'a>(&'a Value);
impl Serialize for Inline<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        let node = self.0;
        let mut map = serializer.serialize_map(None)?;
        if let Some(children) = node["Children"]
            .as_array()
            .filter(|nodes| !nodes.is_empty())
        {
            map.serialize_entry("Children", &children.iter().map(Inline).collect::<Vec<_>>())?;
        }
        for key in [
            "Type",
            "Data",
            "CodeMarkerLen",
            "LinkType",
            "LinkRefLabel",
            "HtmlEntityTokens",
            "Properties",
            "TextMarkType",
            "TextMarkAHref",
            "TextMarkATitle",
            "TextMarkInlineMathContent",
            "TextMarkInlineMemoContent",
            "TextMarkBlockRefID",
            "TextMarkBlockRefSubtype",
            "TextMarkFileAnnotationRefID",
            "TextMarkFlashcardOcclusionID",
            "TextMarkTextContent",
        ] {
            let Some(value) = node.get(key) else { continue };
            if key == "TextMarkTextContent"
                && node["TextMarkBlockRefSubtype"] == "d"
                && node["TextMarkType"]
                    .as_str()
                    .unwrap_or_default()
                    .split_whitespace()
                    .any(|m| m == "block-ref")
            {
                continue;
            }
            match value {
                Value::String(s) if !s.is_empty() => map.serialize_entry(key, s)?,
                Value::Number(n) if n.as_i64() != Some(0) => map.serialize_entry(key, n)?,
                Value::Object(attrs) => {
                    let props: BTreeMap<_, _> = attrs
                        .iter()
                        .filter(|(name, _)| !matches!(name.as_str(), "refcount" | "av-names"))
                        .collect();
                    if !props.is_empty() {
                        map.serialize_entry(key, &props)?;
                    }
                }
                Value::Array(bytes) if !bytes.is_empty() => {
                    let bytes: Vec<u8> = bytes
                        .iter()
                        .filter_map(|v| v.as_u64()?.try_into().ok())
                        .collect();
                    map.serialize_entry(key, &STANDARD.encode(bytes))?;
                }
                _ => (),
            }
        }
        map.end()
    }
}

pub(super) fn rich_revision(source: &Value) -> Result<String> {
    #[derive(Serialize)]
    struct Source {
        spec: u8,
        format: &'static str,
        content: String,
    }
    let nodes: Vec<Value> = serde_json::from_str(source["content"].as_str().ok_or(INVALID_ID)?)
        .map_err(|_| Error::Invalid("无效标题源"))?;
    revision(&Source {
        spec: 1,
        format: "inline-ast",
        content: go_json(&nodes.iter().map(Inline).collect::<Vec<_>>())?,
    })
}

fn attr<'a>(node: &'a Value, name: &str) -> &'a str {
    node[name].as_str().unwrap_or_default()
}

// Only emit fixed markup. Never interpolate raw DOM or arbitrary attributes
// from imported documents. The authoritative inline AST is returned separately.
fn title_fragment(node: &Value) -> String {
    if node["Type"] != "NodeTextMark" {
        let mut text = String::new();
        rich_title::summarize(node, &mut text);
        return siyuan::encode_mark(&text);
    }
    let kind = attr(node, "TextMarkType");
    let has = |name| kind.split_whitespace().any(|k| k == name);
    let field = |name| siyuan::encode_mark(&siyuan::decode_entities(attr(node, name)));
    let mut extra = String::new();
    let mut content = field("TextMarkTextContent");
    if has("inline-math") {
        extra = format!(
            r#" data-subtype="math" data-content="{}" contenteditable="false" class="render-node""#,
            field("TextMarkInlineMathContent")
        );
        content.clear();
    } else if has("block-ref") {
        extra = format!(
            r#" data-subtype="{}" data-id="{}""#,
            field("TextMarkBlockRefSubtype"),
            field("TextMarkBlockRefID")
        );
    } else if has("inline-memo") {
        extra = format!(
            r#" data-inline-memo-content="{}""#,
            field("TextMarkInlineMemoContent")
        );
    } else if has("a") {
        let href = siyuan::decode_entities(attr(node, "TextMarkAHref"));
        if [
            "https://",
            "http://",
            "siyuan://blocks/",
            "assets/",
            "mailto:",
        ]
        .iter()
        .any(|prefix| href.starts_with(prefix))
        {
            extra = format!(r#" data-href="{}""#, siyuan::encode_mark(&href));
        }
    }
    format!(
        r#"<span data-type="{}"{extra}>{content}</span>"#,
        siyuan::encode_mark(kind)
    )
}

fn title(doc: &Document, id: &str) -> Result<Value> {
    if doc.root["ID"] != id {
        return Err(Error::Invalid("title source requires a document ID"));
    }
    let source = &doc.root["DocumentTitle"];
    let empty = doc.root["Properties"]["custom-sy-title-empty"] == "true";
    let (format, html, rev) = if let Some(title) = rich_title::read(&doc.root)? {
        (
            "inline-ast",
            title.nodes.iter().map(title_fragment).collect(),
            rich_revision(source)?,
        )
    } else {
        #[derive(Serialize)]
        struct Plain<'a> {
            format: &'static str,
            text: &'a str,
            empty: bool,
        }
        let rev = revision(&Plain {
            format: "plain",
            text: &doc.title,
            empty,
        })?;
        (
            "plain",
            if empty {
                String::new()
            } else {
                siyuan::encode_mark(&doc.title)
            },
            rev,
        )
    };
    let dom = format!(
        "<div data-document-title=\"true\" data-node-id=\"{id}\" data-node-index=\"1\" data-type=\"NodeParagraph\" class=\"p\"><div contenteditable=\"true\" spellcheck=\"false\">{html}</div><div class=\"protyle-attr\" contenteditable=\"false\">\u{200b}</div></div>"
    );
    Ok(
        json!({"id":id,"notebook":doc.book,"format":format,"text":doc.title,"empty":empty,
        "blockDOM":dom,"source":source,"revision":rev}),
    )
}

fn views(db: &Connection, note: i64, names: &str) -> Result<Value> {
    #[derive(serde::Deserialize)]
    struct Badge {
        id: String,
        name: String,
    }
    let mut output = Vec::new();
    let mut cache = BTreeMap::new();
    let mut bytes = 0;
    let mut q = db.prepare_cached(
        "SELECT coalesce(r.edited,r.data) FROM notes n
        JOIN books b ON b.id=n.book JOIN resources r ON r.workspace=b.workspace
        WHERE n.id=?1 AND r.path IN (?2,b.source_path||'/'||?2)
        ORDER BY r.path=?2 DESC LIMIT 1",
    )?;
    for id in names.split(',').filter(|id| valid(id)) {
        let badge = match cache.entry(id) {
            std::collections::btree_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::btree_map::Entry::Vacant(e) => {
                let parsed = q
                    .query_row((note, format!("storage/av/{id}.json")), |r| {
                        Ok(serde_json::from_slice::<Badge>(r.get_ref(0)?.as_blob()?).ok())
                    })
                    .optional()?
                    .flatten()
                    .filter(|av| av.id == id);
                e.insert(parsed)
            }
        };
        if let Some(av) = badge {
            bytes += av.name.len() + 64;
            if bytes > 32 * 1024 * 1024 {
                return Err(Error::Invalid("返回内容过大"));
            }
            let name = if av.name.is_empty() {
                "Untitled"
            } else {
                av.name.as_str()
            };
            output.push(json!({"id":id,"name":name}));
        }
    }
    Ok(if output.is_empty() {
        Value::Null
    } else {
        Value::Array(output)
    })
}

fn icon(raw: &str) -> &str {
    let icon = raw.trim();
    if icon.contains(['<', '>', '&', '"', '\''])
        || icon.chars().any(char::is_control)
        || icon.starts_with("//")
        || icon.contains(':') && !icon.starts_with("https://") && !icon.starts_with("http://")
    {
        return "";
    }
    if icon
        .split('-')
        .all(|part| part.bytes().all(|b| b.is_ascii_hexdigit()))
        && (icon.split('-').count() > 32
            || icon.split('-').any(|part| {
                part.len() > 6
                    || matches!(
                        u32::from_str_radix(part, 16).ok().and_then(char::from_u32),
                        None | Some('<' | '>' | '&' | '"' | '\'')
                    )
            }))
    {
        return "";
    }
    icon
}

fn scroll_valid(db: &Connection, scroll: &str) -> Result<bool> {
    let Ok(Value::Object(attrs)) = serde_json::from_str(&siyuan::decode_entities(scroll)) else {
        return Ok(false);
    };
    for key in ["zoomInId", "startId", "endId"] {
        if let Some(value) = attrs.get(key).filter(|v| !v.is_null()) {
            let Some(id) = value.as_str() else {
                return Ok(false);
            };
            if !super::exists(db, id)? {
                return Ok(false);
            }
            if key == "zoomInId" {
                break;
            }
        }
    }
    Ok(true)
}

fn info(db: &Connection, id: &str, doc: &Document, refs: bool, av: bool) -> Result<Value> {
    let root_id = attr(&doc.root, "ID");
    let (note,count):(i64,i64)=db.query_row(
        "SELECT n.id,(SELECT count(*) FROM notes c WHERE c.book=n.book AND c.parent=n.id AND c.trash=0)
         FROM source_blocks b JOIN notes n ON n.id=b.note WHERE b.block=? AND n.trash=0",[id],|r|Ok((r.get(0)?,r.get(1)?)))?;
    let mut ial = properties(&doc.root);
    let fields = ial.as_object_mut().ok_or(INVALID_ID)?;
    fields.retain(|k, _| !k.to_ascii_lowercase().starts_with("on"));
    for value in fields.values_mut() {
        if let Some(s) = value.as_str() {
            *value = Value::String(crate::attributes::decode(s));
        }
    }
    if let Some(scroll) = fields.get("scroll").and_then(Value::as_str)
        && !scroll.is_empty()
        && !scroll_valid(db, scroll)?
    {
        fields.remove("scroll");
    }
    fields.insert("title".into(), json!(doc.title));
    fields.insert("type".into(), json!("doc"));
    if valid(root_id) {
        fields
            .entry("updated")
            .or_insert_with(|| json!(&root_id[..14]));
    }
    let ids = if refs {
        Some(
            super::refs::backlinks(db, note, (id != root_id).then_some(id))?
                .refs
                .into_keys()
                .collect::<BTreeSet<_>>(),
        )
    } else {
        None
    };
    let attr_views = if av {
        views(db, note, attr(&ial, "custom-avs"))?
    } else {
        Value::Null
    };
    Ok(
        json!({"id":id,"rootID":root_id,"name":doc.title,"refCount":ids.as_ref().map_or(0,BTreeSet::len),
        "subFileCount":count,"refIDs":ids,"ial":ial,"icon":icon(attr(&ial,"icon")),"attrViews":attr_views}),
    )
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

pub(super) fn query(db: &Connection, path: &str, body: &Value) -> Result<Value> {
    if path == "/api/block/getDocsInfo" {
        let ids = required(body, "ids")?
            .as_array()
            .ok_or(Error::Invalid("Field [ids] should be of type [Array]"))?;
        if ids.len() > 500 {
            return Err(Error::Invalid("请求的块数量过多"));
        }
        let refs = required(body, "refCount")?.as_bool().ok_or(Error::Invalid(
            "Field [refCount] should be of type [Boolean]",
        ))?;
        let av = required(body, "av")?
            .as_bool()
            .ok_or(Error::Invalid("Field [av] should be of type [Boolean]"))?;
        let mut results: Vec<Value> = vec![];
        let mut positions = BTreeMap::<&str, (usize, usize)>::new();
        let mut bytes = 0;
        for id in ids {
            let id = id.as_str().ok_or(INVALID_ID)?;
            if !valid(id) {
                continue;
            }
            let (result, len) = if let Some(&(index, len)) = positions.get(id) {
                (results[index].clone(), len)
            } else {
                let Some(doc) = load(db, id)? else {
                    continue;
                };
                doc.find(id)?;
                let result = info(db, id, &doc, refs, av)?;
                let len = result.to_string().len();
                positions.insert(id, (results.len(), len));
                (result, len)
            };
            bytes += len;
            if bytes > 32 * 1024 * 1024 {
                return Err(Error::Invalid("返回内容过大"));
            }
            results.push(result);
        }
        if results.is_empty() {
            return Err(NOT_FOUND);
        }
        return Ok(Value::Array(results));
    }
    let id = required(body, "id")?.as_str().ok_or(INVALID_ID)?;
    if !valid(id) {
        return Err(INVALID_ID);
    }
    // In the upstream unencrypted store notebook is a routing hint, not a
    // scope filter. Never use it to silently choose between duplicate IDs.
    if path == "/api/block/getDocTitle" && body.get("notebook").is_some() {
        required(body, "notebook")?.as_str().ok_or(INVALID_ID)?;
    }
    let doc = load(db, id)?.ok_or(NOT_FOUND)?;
    doc.find(id)?;
    match path {
        "/api/block/getDocInfo" => info(db, id, &doc, true, true),
        "/api/block/getDocTitle" => title(&doc, id),
        _ => Err(Error::Invalid("暂不支持此接口")),
    }
}
