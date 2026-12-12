//! Native v1/v2 inline-style documents and workspace AV palette. No CSS
//! syntax, URL or HTML reaches a colour field: only normalized #rrggbb.
use super::{BAD, PALETTE, Result, STYLE_LIMIT, Value, fail, fields, json, new_id};
use std::collections::{BTreeMap, BTreeSet, HashSet};

const LABELS: [&str; 4] = ["error", "warning", "info", "success"];
const TEXT: [&str; 3] = ["color", "backgroundColor", "style1"];
const COLS: [&str; 2] = ["color", "backgroundColor"];

fn number(v: &Value) -> Result<i64> {
    if v.is_null() {
        return Ok(0);
    }
    v.as_i64()
        .or_else(|| {
            v.as_f64()
                .filter(|x| x.fract() == 0.0 && x.abs() <= 1e9)
                .map(|x| x as i64)
        })
        .ok_or(BAD)
}

fn boolean(v: &Value) -> Result<bool> {
    if v.is_null() {
        Ok(false)
    } else {
        v.as_bool().ok_or(BAD)
    }
}

fn text(v: &Value) -> Result<&str> {
    if v.is_null() {
        Ok("")
    } else {
        v.as_str().ok_or(BAD)
    }
}

fn list(v: &Value) -> Result<&[Value]> {
    if v.is_null() {
        Ok(&[])
    } else {
        v.as_array().map(Vec::as_slice).ok_or(BAD)
    }
}

fn object(v: &Value, keys: &[&str]) -> Result<()> {
    if v.is_null() { Ok(()) } else { fields(v, keys) }
}

fn field(args: &Value, key: &str, kind: &str, required: bool) -> Result<()> {
    let v = &args[key];
    if v.is_null() {
        if required {
            return Err(fail(format!("Field [{key}] is required")));
        }
    } else if !match kind {
        "Number" => v.is_number(),
        "Array" => v.is_array(),
        "String" => v.is_string(),
        _ => false,
    } {
        return Err(fail(format!("Field [{key}] should be of type [{kind}]")));
    }
    Ok(())
}

fn theme(input: &Value, desc: &str, custom: bool) -> Result<Value> {
    if !custom && (input["light"].is_null() || input["dark"].is_null()) {
        return Err(fail(format!("{desc} must define light and dark themes")));
    }
    let mut out = json!({"light":{},"dark":{}});
    for which in ["light", "dark"] {
        object(&input[which], &COLS)?;
        for key in COLS {
            let source = text(&input[which][key])?;
            let value = source.trim().to_ascii_lowercase();
            if !custom && value.is_empty() {
                continue;
            }
            if value.len() != 7
                || !value.starts_with('#')
                || !value.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit)
            {
                let detail = if custom {
                    let role = if key == "color" {
                        "foreground"
                    } else {
                        "background"
                    };
                    format!("invalid {role} color [{source}]")
                } else {
                    format!("invalid {key}: color [{source}] must use #RRGGBB format")
                };
                return Err(fail(format!("invalid {which} theme of {desc}: {detail}")));
            }
            out[which][key] = Value::String(value);
        }
    }
    if COLS.iter().all(|k| out["light"][*k].is_null()) {
        return Err(fail(format!("{desc} must define color or backgroundColor")));
    }
    if COLS
        .iter()
        .any(|k| out["light"][*k].is_null() != out["dark"][*k].is_null())
    {
        return Err(fail(format!(
            "{desc} must use the same fields in light and dark themes"
        )));
    }
    Ok(out)
}

fn custom_styles(values: &Value, generate: bool) -> Result<Vec<Value>> {
    let entries = list(values)?;
    if entries.len() > 64 {
        return Err(fail("inline styles count exceeds the 64 item limit"));
    }
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for v in entries {
        if v.is_null() {
            return Err(fail("inline style must not be null"));
        }
        fields(v, &["id", "name", "hidden", "light", "dark"])?;
        let mut id = text(&v["id"])?.trim().to_owned();
        if id.is_empty() && generate {
            id = new_id();
        }
        if !crate::api::valid(&id) {
            return Err(fail(format!("invalid inline style ID [{id}]")));
        }
        if !seen.insert(id.clone()) {
            return Err(fail(format!("duplicate inline style ID [{id}]")));
        }
        let name = text(&v["name"])?.trim();
        if name.is_empty() {
            return Err(fail("inline style name must not be empty"));
        }
        if name.chars().count() > 64 {
            return Err(fail("inline style name exceeds the 64 character limit"));
        }
        if name.contains(['<', '>', '"', '\'']) || name.chars().any(char::is_control) {
            return Err(BAD);
        }
        let mut item = theme(v, &format!("inline style [{id}]"), false)?;
        item["id"] = Value::String(id);
        item["name"] = json!(name);
        if boolean(&v["hidden"])? {
            item["hidden"] = json!(true);
        }
        out.push(item);
    }
    Ok(out)
}

fn label_id(v: &Value, hidden: bool) -> Result<usize> {
    let id = text(v)?.trim();
    LABELS.iter().position(|name| *name == id).ok_or_else(|| {
        let tag = if hidden { "hidden " } else { "" };
        fail(format!("invalid {tag}builtin style ID [{id}]"))
    })
}

fn check_index(index: i64) -> Result<()> {
    if !(1..=14).contains(&index) {
        return Err(fail(format!(
            "builtin color index [{index}] must be between 1 and 14"
        )));
    }
    Ok(())
}

fn builtin(v: &Value) -> Result<Value> {
    object(v, &["colors", "styles", "hidden"])?;
    let mut colors = BTreeMap::new();
    for c in list(&v["colors"])? {
        if c.is_null() {
            return Err(fail("builtin color must not be null"));
        }
        fields(c, &["index", "light", "dark"])?;
        let idx = number(&c["index"])?;
        check_index(idx)?;
        if colors.contains_key(&idx) {
            return Err(fail(format!("duplicate builtin color index [{idx}]")));
        }
        let mut item = theme(c, &format!("builtin color [{idx}]"), false)?;
        item["index"] = json!(idx);
        colors.insert(idx, item);
    }
    let mut styles = BTreeMap::new();
    for style in list(&v["styles"])? {
        if style.is_null() {
            return Err(fail("builtin style must not be null"));
        }
        fields(style, &["id", "light", "dark"])?;
        let index = label_id(&style["id"], false)?;
        let label = LABELS[index];
        if styles.contains_key(&index) {
            return Err(fail(format!("duplicate builtin style ID [{label}]")));
        }
        let mut item = theme(style, &format!("builtin style [{label}]"), false)?;
        item["id"] = json!(label);
        styles.insert(index, item);
    }
    let source = &v["hidden"];
    object(source, &["color", "backgroundColor", "style1", "av"])?;
    let mut hidden = json!({});
    for key in ["color", "backgroundColor", "av"] {
        let max = if key == "av" { 14 } else { 13 };
        let mut indexes = BTreeSet::new();
        for entry in list(&source[key])? {
            let index = number(entry)?;
            if !(1..=max).contains(&index) {
                return Err(fail(format!(
                    "hidden builtin {key} index [{index}] must be between 1 and {max}"
                )));
            }
            indexes.insert(index);
        }
        hidden[key] = json!(indexes);
    }
    let ids = list(&source["style1"])?
        .iter()
        .map(|v| label_id(v, true))
        .collect::<Result<BTreeSet<_>>>()?;
    hidden["style1"] = json!(ids.into_iter().map(|i| LABELS[i]).collect::<Vec<_>>());
    Ok(json!({"colors":colors.into_values().collect::<Vec<_>>(),
        "styles":styles.into_values().collect::<Vec<_>>(),"hidden":hidden}))
}

fn order(saved: &Value, defaults: Vec<String>) -> Result<Value> {
    let mut pending = defaults.iter().map(String::as_str).collect::<HashSet<_>>();
    let mut result = Vec::new();
    for v in list(saved)? {
        let key = text(v)?;
        if pending.remove(key) {
            result.push(key);
        }
    }
    result.extend(
        defaults
            .iter()
            .filter(|k| pending.contains(k.as_str()))
            .map(String::as_str),
    );
    Ok(json!(result))
}

fn numbered(n: i64) -> Vec<String> {
    (1..=n).map(|i| i.to_string()).collect()
}

fn text_order(source: &Value, styles: &[Value]) -> Result<Value> {
    object(source, &TEXT)?;
    let mut result = json!({});
    for key in TEXT {
        let mut defaults = if key == "style1" {
            LABELS.iter().map(|s| s.to_string()).collect()
        } else {
            numbered(13)
        };
        for style in styles {
            let light = &style["light"];
            let kind = if light["color"].is_null() {
                "backgroundColor"
            } else if light["backgroundColor"].is_null() {
                "color"
            } else {
                "style1"
            };
            if kind == key {
                defaults.push(text(&style["id"])?.to_owned());
            }
        }
        result[key] = order(&source[key], defaults)?;
    }
    Ok(result)
}

fn av(source: &Value) -> Result<Value> {
    object(source, &["colors", "order"])?;
    let values = list(&source["colors"])?;
    if values.len() > 64 {
        return Err(fail(
            "attribute view custom colors count exceeds the 64 item limit",
        ));
    }
    let mut colors = BTreeMap::new();
    for c in values {
        if c.is_null() {
            return Err(fail("attribute view custom color must not be null"));
        }
        fields(c, &["index", "hidden", "light", "dark"])?;
        let idx = number(&c["index"])?;
        if !(15..=78).contains(&idx) {
            return Err(fail(format!(
                "attribute view custom color index [{idx}] is out of range [15, 78]"
            )));
        }
        let mut item = theme(c, &format!("attribute view custom color [{idx}]"), true)?;
        item["index"] = json!(idx);
        if boolean(&c["hidden"])? {
            item["hidden"] = json!(true);
        }
        if colors.insert(idx, item).is_some() {
            return Err(fail(format!(
                "duplicated attribute view custom color index [{idx}]"
            )));
        }
    }
    let mut defaults = numbered(14);
    defaults.extend(colors.keys().map(i64::to_string));
    Ok(
        json!({"colors":colors.into_values().collect::<Vec<_>>(),"order":order(&source["order"],defaults)?}),
    )
}

pub(super) fn indexes(data: &Value) -> BTreeSet<i64> {
    data["av"]["colors"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| c["index"].as_i64())
        .collect()
}

fn normalize(source: &Value, generate: bool) -> Result<Value> {
    let styles = custom_styles(&source["styles"], generate)?;
    let result = json!({"version":2,"styles":styles,"builtin":builtin(&source["builtin"])?,
        "av":av(&source["av"])?,"order":text_order(&source["order"],&styles)?});
    if serde_json::to_vec_pretty(&result).map_err(|_| BAD)?.len() > STYLE_LIMIT {
        return Err(fail("inline styles file exceeds the 1048576 byte limit"));
    }
    Ok(result)
}

pub(super) fn empty() -> Result<Value> {
    normalize(&json!({}), false)
}

pub(super) fn load(source: &Value) -> Result<Value> {
    fields(source, &["version", "styles", "builtin", "order", "av"])?;
    if !matches!(number(&source["version"])?, 1 | 2) {
        return Err(BAD);
    }
    normalize(source, false)
}

fn patch_palette(args: &Value, mut dest: Value) -> Result<Value> {
    dest["av"] = json!({"colors":args["colors"],"order":args["order"]});
    let mut seen = HashSet::new();
    for patch in list(&args["builtinColors"])? {
        if patch.is_null() {
            return Err(fail(
                "workspace attribute view builtin color update must not be null",
            ));
        }
        fields(patch, &["index", "customized", "light", "dark", "hidden"])?;
        let idx = number(&patch["index"])?;
        check_index(idx)?;
        if !seen.insert(idx) {
            return Err(fail(format!(
                "duplicate workspace attribute view builtin color update [{idx}]"
            )));
        }
        let colors = dest["builtin"]["colors"].as_array_mut().ok_or(BAD)?;
        colors.retain(|v| v["index"] != idx);
        if boolean(&patch["customized"])? {
            colors.push(json!({"index":idx,"light":patch["light"],"dark":patch["dark"]}));
        }
        let hidden = dest["builtin"]["hidden"]["av"].as_array_mut().ok_or(BAD)?;
        hidden.retain(|v| v != idx);
        if boolean(&patch["hidden"])? {
            hidden.push(json!(idx));
        }
    }
    normalize(&dest, true)
}

pub(super) fn save(path: &str, args: &Value, current: &Value) -> Result<Value> {
    if path == PALETTE {
        fields(args, &["colors", "order", "builtinColors", "app"])?;
        for key in ["colors", "order", "builtinColors"] {
            field(args, key, "Array", key != "builtinColors")?;
        }
        field(args, "app", "String", false)?;
        return patch_palette(args, current.clone());
    }
    fields(
        args,
        &["version", "styles", "builtin", "order", "av", "app"],
    )?;
    field(args, "version", "Number", true)?;
    field(args, "styles", "Array", true)?;
    field(args, "app", "String", false)?;
    match args["version"].as_f64() {
        Some(1.0) => {
            let mut next = current.clone();
            next["styles"] = args["styles"].clone();
            normalize(&next, true)
        }
        Some(2.0) => normalize(args, true),
        _ => Err(fail("unsupported inline styles version")),
    }
}
