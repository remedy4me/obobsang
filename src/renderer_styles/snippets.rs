//! Manage inert source text. The original renderer executes enabled snippets
//! even when it requests the unfiltered list, so enforce this on every read.
use super::{
    BAD, DISABLED, LIMIT, REMOVE, Result, SNIPPET_LIMIT, SNIPPETS, Value, encode_native, fail,
    fields, json, new_id,
};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::HashSet;

// Field order is part of the upstream SHA-256 revision.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Snippet {
    id: String,
    name: String,
    #[serde(rename = "type")]
    kind: String,
    enabled: bool,
    disabled_in_publish: bool,
    content: String,
}

fn field<'a>(value: &'a Value, key: &str, kind: &str, required: bool) -> Result<&'a Value> {
    let input = &value[key];
    if input.is_null() {
        if required {
            let reason = if value.get(key).is_some() {
                "must not be null"
            } else {
                "is required"
            };
            return Err(fail(format!("Field [{key}] {reason}")));
        }
    } else {
        let actual = match input {
            Value::String(_) => "string",
            Value::Bool(_) => "bool",
            Value::Number(_) => "number",
            Value::Array(_) => "array",
            _ => "object",
        };
        if !matches!(
            (actual, kind),
            ("array", "[]json.RawMessage") | ("number", "float64")
        ) && actual != kind
        {
            return Err(fail(format!(
                "Field [{key}] has an invalid type: json: cannot unmarshal {actual} into Go value of type {kind}"
            )));
        }
    }
    Ok(input)
}

fn trimmed<'a>(args: &'a Value, key: &str) -> Result<&'a str> {
    let s = field(args, key, "string", true)?
        .as_str()
        .ok_or(BAD)?
        .trim();
    if s.is_empty() {
        return Err(fail(format!("Field [{key}] must not be empty")));
    }
    Ok(s)
}

fn parse(value: &Value, import: bool) -> Result<Snippet> {
    if value.is_null() {
        return Err(fail("value must not be null"));
    }
    fields(
        value,
        &[
            "id",
            "name",
            "type",
            "enabled",
            "disabledInPublish",
            "content",
        ],
    )?;
    let string = |key| {
        field(value, key, "string", !import).map(|v| v.as_str().unwrap_or_default().to_owned())
    };
    Ok(Snippet {
        id: string("id")?,
        name: string("name")?,
        kind: string("type")?,
        enabled: field(value, "enabled", "bool", !import)?
            .as_bool()
            .unwrap_or(false),
        disabled_in_publish: field(value, "disabledInPublish", "bool", false)?
            .as_bool()
            .unwrap_or(false),
        content: string("content")?,
    })
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Native,
    Save,
    Stored,
}

fn normalize(value: &Value, mode: Mode) -> Result<Vec<Snippet>> {
    let array = value.as_array().ok_or(BAD)?;
    if array.len() > 256 {
        return Err(LIMIT);
    }
    let mut seen = HashSet::new();
    let mut snippets = Vec::new();
    for (index, v) in array.iter().enumerate() {
        let mut s = parse(v, mode == Mode::Native).map_err(|e| {
            fail(format!(
                "Field [snippets] has an invalid type: element [{index}]: {e}"
            ))
        })?;
        if s.id.is_empty() && mode != Mode::Stored {
            s.id = new_id();
        }
        // The renderer interpolates data-id and data-type into an HTML
        // template. Do not accept arbitrary IDs or tag/attribute syntax.
        if s.id.is_empty()
            || s.id.len() > 128
            || !s
                .id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            || !matches!(s.kind.as_str(), "css" | "js")
            || s.name.contains('\0')
            || s.content.contains('\0')
        {
            return Err(BAD);
        }
        if !seen.insert(s.id.clone()) {
            return Err(fail("duplicate snippet ID"));
        }
        if s.name.len() > 4096 || s.content.len() > 1024 * 1024 {
            return Err(LIMIT);
        }
        if mode == Mode::Save && s.kind == "css" {
            let css = s.content.to_ascii_lowercase();
            if css.contains("</style") || css.contains("<script") {
                return Err(fail("invalid css snippet content"));
            }
        }
        if mode == Mode::Save && s.enabled {
            return Err(DISABLED);
        }
        s.enabled = false;
        snippets.push(s);
    }
    if encode_native(&snippets)?.len() > SNIPPET_LIMIT {
        return Err(LIMIT);
    }
    Ok(snippets)
}

fn revision(items: &[Snippet]) -> Result<String> {
    Ok(Sha256::digest(encode_native(&items)?.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

pub(super) fn import(value: &Value) -> Result<Value> {
    if value.is_null() {
        return Ok(json!([]));
    }
    Ok(json!(normalize(value, Mode::Native)?))
}

pub(super) fn run(path: &str, args: &Value, current: Value) -> Result<(Value, Option<Value>)> {
    let mut items = normalize(&current, Mode::Stored)?;
    match path {
        SNIPPETS => {
            let typ = trimmed(args, "type")?;
            let enabled = field(args, "enabled", "float64", true)?
                .as_f64()
                .ok_or(BAD)?;
            let keyword = field(args, "keyword", "string", false)?
                .as_str()
                .unwrap_or_default()
                .trim()
                .to_lowercase();
            let token = revision(&items)?;
            items.retain(|s| {
                (enabled == 2.0 || enabled.trunc() == 0.0)
                    && (typ == "all" || typ == s.kind)
                    && (keyword.is_empty()
                        || s.name.to_lowercase().contains(&keyword)
                        || s.content.to_lowercase().contains(&keyword))
            });
            Ok((json!({"snippets":items,"revision":token}), None))
        }
        REMOVE => {
            fields(args, &["id"])?;
            let id = trimmed(args, "id")?;
            if let Some(index) = items.iter().position(|s| s.id == id) {
                let removed = items.remove(index);
                Ok((json!(removed), Some(json!(items))))
            } else {
                Ok((Value::Null, None))
            }
        }
        _ => {
            fields(args, &["snippets", "revision"])?;
            let data = field(args, "snippets", "[]json.RawMessage", true)?;
            let expected = field(args, "revision", "string", false)?.as_str();
            let next = normalize(data, Mode::Save)?;
            if let Some(expected) = expected
                && revision(&items)? != expected
            {
                return Err(fail("snippet revision conflict"));
            }
            Ok((Value::Null, Some(json!(next))))
        }
    }
}
