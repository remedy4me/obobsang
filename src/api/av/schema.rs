//! Only expose fields in the Go response contract, with Go zero values,
//! pointer defaults and omitempty. Unknown stored fields never reach JSON.
//! See tests/av_contract_schema.py for the offline allowlist generator.
use super::{INVALID, LIMIT};
use crate::Result;
use serde_json::{Value, json};
use std::{collections::BTreeMap, sync::LazyLock};

type Contract = BTreeMap<&'static str, BTreeMap<&'static str, &'static str>>;
static SCHEMA: LazyLock<Contract> =
    LazyLock::new(|| serde_json::from_str(include_str!("schema.json")).expect("AV contract"));

fn empty(kind: &str, v: &Value) -> bool {
    if v.is_null() {
        return true;
    }
    if kind.starts_with('*') {
        return false;
    }
    match v {
        Value::String(s) => s.is_empty(),
        Value::Number(n) => n.as_f64() == Some(0.0),
        Value::Bool(b) => !*b,
        Value::Array(a) => a.is_empty(),
        Value::Object(m) => kind.starts_with("map") && m.is_empty(),
        Value::Null => true,
    }
}

fn project(kind: &str, mut v: Value, budget: &mut usize, depth: usize) -> Result<Value> {
    if depth > 72 || *budget == 0 {
        return Err(LIMIT);
    }
    *budget -= 1;
    if let Some(inner) = kind.strip_prefix('*') {
        if v.is_null() {
            return Ok(v);
        }
        return project(inner, v, budget, depth + 1);
    }
    if let Some(inner) = kind.strip_prefix("[]") {
        if !v.is_null() {
            for item in v.as_array_mut().ok_or(INVALID)? {
                *item = project(inner, item.take(), budget, depth + 1)?;
            }
        }
        return Ok(v);
    }
    if let Some(inner) = kind.strip_prefix("map[string]") {
        if !v.is_null() {
            for item in v.as_object_mut().ok_or(INVALID)?.values_mut() {
                *item = project(inner, item.take(), budget, depth + 1)?;
            }
        }
        return Ok(v);
    }
    if let Some(fields) = SCHEMA.get(kind) {
        if v.is_null() {
            v = json!({})
        }
        let object = v.as_object_mut().ok_or(INVALID)?;
        // Reject aliases which Go's case-insensitive JSON decoder could
        // bind to a different typed field than our authorization checks.
        if object.keys().any(|k| {
            !fields.contains_key(k.as_str()) && fields.keys().any(|f| f.eq_ignore_ascii_case(k))
        }) {
            return Err(INVALID);
        }
        object.retain(|k, _| fields.contains_key(k.as_str()));
        for (&key, &spec) in fields {
            let ty = spec.trim_end_matches('?');
            let value = object.remove(key).unwrap_or_default();
            if value.is_null() && spec.ends_with('?') {
                continue;
            }
            let result = project(ty, value, budget, depth + 1)?;
            if !spec.ends_with('?') || !empty(ty, &result) {
                object.insert(key.into(), result);
            }
        }
        return Ok(v);
    }
    match kind {
        "string" if v.is_string() || v.is_null() => Ok(if v.is_null() { json!("") } else { v }),
        "bool" if v.is_boolean() || v.is_null() => Ok(if v.is_null() { json!(false) } else { v }),
        "int" | "int64" if v.is_i64() || v.is_null() => Ok(if v.is_null() { json!(0) } else { v }),
        "float64" if v.is_number() || v.is_null() => Ok(if v.is_null() { json!(0) } else { v }),
        _ => Err(INVALID),
    }
}

pub(super) fn response(doc: Value) -> Result<Value> {
    let mut data = project("AVAttributeViewData", doc, &mut 2_000_000, 0)?;
    if data["customColors"].is_null() {
        data["customColors"] = json!([])
    }
    data["viewID"] = data["views"][0]["id"].as_str().unwrap_or_default().into();
    Ok(data)
}
