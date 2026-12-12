//! Preview notebook-local logical document targets. Never open a template
//! path, load a user's global settings, run Go templates, or reserve an ID.
use super::{address, docs, exists, optional_bool, paths, required_string, valid};
use crate::{Error, Result, blocks, templates::date::Calendar};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

const UNAVAILABLE: Error = Error::Invalid("notebook not found");
const UNSUPPORTED: Error = Error::Invalid("暂不支持此本地文档目标");
const CONFIG: Error = Error::Invalid("笔记本配置无效");
const INVALID: Error = Error::Invalid("invalid structured document target");
const CONTEXT: Error = Error::Invalid("invalid document creation context");

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Structured {
    version: u8,
    notebook: String,
    anchor: Anchor,
    up: u8,
    parents: Vec<String>,
    title: String,
    on_missing_parent: String,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Anchor {
    kind: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    id: String,
}
struct Target {
    book: String,
    path: String,
    structured: Option<Structured>,
    template: String,
    revision: String,
}

fn field<'a>(v: &'a Value, key: &str) -> Result<&'a str> {
    if v[key].is_null() {
        return Ok("");
    }
    required_string(v, key)
}
fn local_path(s: &str) -> Result<&str> {
    if s.len() > 4096
        || s.contains(['\\', '\0'])
        || s.contains("://")
        || s.starts_with("//")
        || s.split('/').any(|p| p == ".." || p.starts_with('.'))
    {
        return Err(UNSUPPORTED);
    }
    Ok(s)
}
fn target(db: &Connection, source: &str, purpose: &str) -> Result<Target> {
    let prefix = match purpose {
        "document" => "docCreate",
        "reference" => "refCreate",
        "dailyNote" => "dailyNote",
        _ => return Err(Error::Invalid("Field [purpose] has an invalid value")),
    };
    if !valid(source) {
        return Err(Error::Invalid("invalid document target source or purpose"));
    }
    let row = paths::notebook(db, source).map_err(|_| UNAVAILABLE)?.row;
    let bytes: Option<Vec<u8>> = db.query_row(
        "SELECT coalesce(r.edited,r.data),b.workspace IS NULL,b.name,b.sort FROM books b LEFT JOIN resources r
        ON r.workspace=b.workspace AND r.path=b.source_path||'/.siyuan/conf.json' WHERE b.id=?",
        [row],
        |r| if r.get::<_,bool>(1)? {
            Ok(Some(crate::notebook::new_config(&r.get::<_,String>(2)?, r.get(3)?)))
        } else { r.get(0) },
    )?;
    let bytes = bytes.ok_or(Error::Invalid("notebook configuration is missing"))?;
    if bytes.len() > 1 << 20 {
        return Err(CONFIG);
    }
    let raw = std::str::from_utf8(&bytes).map_err(|_| CONFIG)?;
    crate::unique_json::check(raw)?;
    let v: Value = serde_json::from_str(raw).map_err(|_| CONFIG)?;
    if !v.is_object()
        || !matches!(v["encrypted"], Value::Null | Value::Bool(false))
        || !v["boxCrypt"].is_null()
    {
        return Err(CONFIG);
    }
    let template = if purpose == "reference" {
        ""
    } else {
        field(&v, &format!("{prefix}TemplatePath"))?
    };
    if !template.is_empty() {
        local_path(template)?;
        if !template.to_lowercase().ends_with(".md")
            || template.contains(':')
            || (template.starts_with('/')
                && template[1..].contains('/')
                && !template.starts_with("/templates/"))
        {
            return Err(UNSUPPORTED);
        }
    }
    let template = template.to_owned();
    let config = &v[format!("{prefix}Target")];
    let mut path = String::new();
    let (book, structured, revision) = if !config.is_null() {
        let st = Structured::deserialize(config).map_err(|_| INVALID)?;
        if st.version != 2
            || !valid(&st.notebook)
            || st.parents.len() > 128
            || st.up > 128
            || !matches!(st.on_missing_parent.as_str(), "create" | "error")
        {
            return Err(INVALID);
        }
        match st.anchor.kind.as_str() {
            "notebookRoot" | "context" if st.anchor.id.is_empty() => {}
            "document" if valid(&st.anchor.id) => {}
            _ => return Err(INVALID),
        }
        let revision = docs::revision(&(1, source, purpose, &st, &template))?;
        (st.notebook.clone(), Some(st), revision)
    } else {
        let local_box = if purpose == "dailyNote" {
            source
        } else {
            field(&v, &format!("{prefix}SaveBox"))?
        };
        let local = field(&v, &format!("{prefix}SavePath"))?;
        let book = if local_box.is_empty() {
            source
        } else {
            local_box
        };
        path = local_path(local.trim())?.to_owned();
        if book != source && !path.is_empty() && !path.starts_with('/') {
            path.insert(0, '/')
        }
        let revision = docs::revision(&(
            1, source, purpose, book, &path, &template, local_box, local, &template,
        ))?;
        (book.to_owned(), None, revision)
    };
    if book != source {
        let dest = paths::notebook(db, &book).map_err(|_| UNAVAILABLE)?;
        if !db.prepare_cached("SELECT 1 FROM books a JOIN books b ON a.workspace=b.workspace WHERE a.id=? AND b.id=?")?.exists((row,dest.row))?{return Err(UNAVAILABLE)}
    }
    if let Some(st) = &structured
        && st.anchor.kind == "document"
    {
        let dest = paths::notebook(db, &book).map_err(|_| UNAVAILABLE)?;
        if paths::find(db, &st.anchor.id, Some(dest.row))?.is_none() {
            return Err(UNAVAILABLE);
        }
    }
    Ok(Target {
        book,
        path,
        template,
        structured,
        revision,
    })
}

fn render(clock: &Calendar, mut text: &str) -> Result<String> {
    let mut out = String::new();
    while let Some((prefix, tail)) = text.split_once("{{") {
        let (expr, rest) = tail.split_once("}}").ok_or(UNSUPPORTED)?;
        let (source, pipe) = expr.split_once('|').ok_or(UNSUPPORTED)?;
        if source.trim() != "now" {
            return Err(UNSUPPORTED);
        }
        let fmt = pipe.trim().strip_prefix("date ").ok_or(UNSUPPORTED)?.trim();
        let layout: String = serde_json::from_str(fmt).map_err(|_| UNSUPPORTED)?;
        out.push_str(prefix);
        out.push_str(&clock.format(&layout)?);
        if out.len() > 4096 {
            return Err(UNSUPPORTED);
        }
        text = rest;
    }
    out.push_str(text);
    if out.len() > 4096 || out.contains("}}") {
        return Err(UNSUPPORTED);
    }
    Ok(out)
}

fn clock(db: &Connection, v: &Value) -> Result<Calendar> {
    let raw = field(v, "time")?;
    let now = if !raw.is_empty() {
        let value = chrono::DateTime::parse_from_rfc3339(raw).map_err(|_| CONTEXT)?;
        value
            .naive_local()
            .and_local_timezone(chrono::Local)
            .single()
            .ok_or(CONTEXT)?
            .timestamp()
    } else if !v["date"].is_null() {
        super::daily::day(db, &v["date"])?.0
    } else {
        db.query_row("SELECT unixepoch()", [], |r| r.get(0))?
    };
    Calendar::at(db, now)
}
pub(super) fn resolve(
    db: &Connection,
    book: &str,
    parent: &Value,
    child: Option<&str>,
) -> Result<Value> {
    let start = if parent.is_null() {
        json!({"kind":"root"})
    } else {
        json!({"kind":"document","id":parent})
    };
    let names = child.into_iter().collect::<Vec<_>>();
    let result = address::resolve(db, &json!({"notebook":book,"start":start,"segments":names}))
        .map_err(|err| match err {
            Error::Api { data, .. } if data["reason"] == "parentUnavailable" => {
                Error::Invalid("sql: no rows in result set")
            }
            other => other,
        })?;
    if result["status"] == "ambiguous" {
        return Err(Error::Invalid("多个同名文档，无法确定创建目标"));
    }
    Ok(result)
}

fn plan(db: &Connection, v: &Value, mut t: Target) -> Result<Value> {
    let source = required_string(v, "notebook")?;
    let id = required_string(v, "id")?;
    let context = &v["contextID"];
    if !valid(id) || (!context.is_null() && !context.as_str().is_some_and(valid)) {
        return Err(CONTEXT);
    }
    if !v["ancestorChoices"].is_null()
        && !v["ancestorChoices"].as_array().is_some_and(Vec::is_empty)
    {
        return Err(UNSUPPORTED);
    }
    let revision = field(v, "targetRevision")?;
    if !revision.is_empty() && revision != t.revision {
        return Err(Error::Invalid(
            "document creation target changed after selection",
        ));
    }
    let reuse = optional_bool(v, "reuse")?;
    let child = match field(v, "placement")? {
        "" | "configured" => false,
        "child" => true,
        _ => return Err(Error::Invalid("Field [placement] has an invalid value")),
    };
    if child {
        t.book = source.to_owned();
    }
    let clock = clock(db, v)?;
    let provided = v
        .get("title")
        .map(|_| required_string(v, "title"))
        .transpose()?;
    let mut parent = Value::Null;
    let mut parents = vec![];
    let mut require = false;
    let title = if let Some(st) = &t.structured {
        if child {
            parent = context.clone()
        } else {
            match st.anchor.kind.as_str() {
                "context" => {
                    if source != t.book || context.is_null() {
                        return Err(Error::Invalid(
                            "document target requires context in the target notebook",
                        ));
                    }
                    parent = context.clone();
                }
                "document" => parent = st.anchor.id.clone().into(),
                _ => (),
            }
            for _ in 0..st.up {
                if parent.is_null() {
                    return Err(Error::Invalid(
                        "document target goes above the notebook root",
                    ));
                }
                parent = resolve(db, &t.book, &parent, None)?["resolved"]["parentID"].clone();
            }
            for name in &st.parents {
                parents.push(render(&clock, name)?);
            }
            require = st.on_missing_parent == "error";
        }
        if let Some(s) = provided {
            s.to_owned()
        } else {
            render(&clock, &st.title)?
        }
    } else {
        let rendered = render(&clock, &t.path)?;
        let path = rendered.strip_suffix(".sy").unwrap_or(&rendered).trim();
        if child || (!path.starts_with('/') && t.book == source) {
            parent = context.clone();
        }
        let mut parts = path
            .split('/')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>();
        let name = if path.ends_with('/') {
            ""
        } else {
            parts.pop().unwrap_or_default()
        };
        if !child {
            parents.extend(parts.into_iter().map(str::to_owned));
        }
        provided.unwrap_or(name).trim().to_owned()
    };
    if parents.len() > 128 {
        return Err(UNSUPPORTED);
    }
    for name in parents.iter().chain([&title]) {
        if name.chars().count() > 512
            || name.chars().any(char::is_control)
            || matches!(name.as_str(), "." | "..")
            || name.trim() != name
        {
            return Err(Error::Invalid("invalid document title"));
        }
    }
    if parents.iter().any(String::is_empty) {
        return Err(Error::Invalid("document ancestor title must not be empty"));
    }
    if !t.template.is_empty() {
        let name = t.template.trim_start_matches('/');
        let present=db.prepare_cached("SELECT 1 FROM accessible_resources r JOIN books b ON r.workspace=b.workspace WHERE b.source_path=? AND r.path=?")?.exists((&t.book,format!("templates/{name}")))?;
        if !present {
            return Err(Error::Api {
                code: -1,
                msg: format!("content template [{name}] not found"),
                data: Value::Null,
            });
        }
    }
    let initial = resolve(db, &t.book, &parent, None)?;
    let mut revision = initial["start"]["revision"].clone();
    let depth = initial["resolved"]["depth"].as_u64().unwrap_or_default();
    if depth + parents.len() as u64 + 1 > 7 {
        return Err(Error::Invalid(
            "The current settings do not allow the creation of sub-documents under a document 7 levels deep",
        ));
    }
    let mut steps = vec![];
    let mut conditions = vec![];
    let mut missing = false;
    let mut generated = std::collections::HashSet::new();
    for (i, name) in parents.iter().chain([&title]).enumerate() {
        let final_doc = i == parents.len();
        if !missing && (!final_doc || (reuse && !name.is_empty())) {
            let resolution = resolve(db, &t.book, &parent, Some(name))?;
            if resolution["status"] == "resolved" {
                let doc = &resolution["resolved"];
                if final_doc {
                    return Ok(
                        json!({"notebook":t.book,"title":title,"existingID":doc["id"],"steps":[]}),
                    );
                }
                conditions.push(json!({"parentID":parent,"title":name,"expectedID":doc["id"]}));
                parent = doc["id"].clone();
                revision = doc["revision"].clone();
                continue;
            }
        }
        if !final_doc && require {
            return Err(Error::Api {
                code: -1,
                msg: format!("document ancestor [{name}] does not exist"),
                data: Value::Null,
            });
        }
        let key = if final_doc {
            id.to_owned()
        } else {
            let timestamp: String = db.query_row(
                "SELECT strftime('%Y%m%d%H%M%S','now','localtime')",
                [],
                |r| r.get(0),
            )?;
            blocks::new_id(db, &timestamp)?
        };
        if key == t.book || exists(db, &key)? || !generated.insert(key.clone()) {
            return Err(Error::Invalid("document ID already exists"));
        }
        let mut step = json!({"notebook":t.book,"parentID":parent,"id":key,"title":{"format":"plain","text":name},"markdown":""});
        if !missing {
            step["expectedParentRevision"] = revision.clone();
        }
        if !child {
            step["expectedTarget"] =
                json!({"notebook":source,"purpose":v["purpose"],"revision":t.revision})
        }
        if !final_doc {
            conditions.push(json!({"parentID":parent,"title":name,"expectedID":null}));
        } else if !t.template.is_empty() {
            step["docCreateTemplatePath"] = t.template.clone().into();
        }
        if !conditions.is_empty() {
            step["nameConditions"] = json!(conditions)
        }
        steps.push(step);
        if !final_doc {
            conditions.last_mut().ok_or(UNSUPPORTED)?["expectedID"] = key.clone().into();
            parent = key.into();
            missing = true;
        }
    }
    Ok(json!({"notebook":t.book,"title":title,"steps":steps}))
}

pub(super) fn query(db: &Connection, path: &str, v: &Value) -> Result<Value> {
    let source = required_string(v, "notebook")?;
    let purpose = match path {
        "/api/filetree/getDocCreateSavePath" => "document",
        "/api/filetree/getRefCreateSavePath" => "reference",
        "/api/filetree/getShorthandSavePath" => {
            // No global desktop shorthand overrides are imported.
            paths::notebook(db,source).map_err(|_|Error::Invalid("The shorthand save notebook is unavailable. Select an opened non-encrypted notebook in Settings - Document"))?;
            return Ok(json!({"box":source,"path":""}));
        }
        _ => required_string(v, "purpose")?,
    };
    let t = target(db, source, purpose)?;
    match path {
        "/api/filetree/getDocCreateTarget" => {
            let config = if let Some(st) = t.structured {
                json!(st)
            } else {
                json!({"version":1,"notebook":t.book,"path":t.path})
            };
            Ok(json!({"target":config,"docCreateTemplatePath":t.template,"revision":t.revision}))
        }
        "/api/filetree/planDocCreate" => plan(db, v, t),
        _ => {
            if t.structured.is_some() {
                return Err(Error::Api {
                    code: -1,
                    msg: "use getDocCreateTarget for a structured template".into(),
                    data: json!({"reason":"structuredTemplateRequired"}),
                });
            }
            let path = render(&clock(db, &Value::Null)?, &t.path)?;
            let mut out = json!({"box":t.book,"path":path});
            if purpose == "document" {
                out["docCreateTemplatePath"] = t.template.into();
            }
            Ok(out)
        }
    }
}
