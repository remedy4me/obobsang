use super::*;

pub(super) fn outline(
    notes: &Connection,
    db: &Connection,
    op: &str,
    args: &Value,
) -> Result<Value> {
    let doc = args["docID"].as_str().ok_or(INVALID)?.trim();
    let Some(note) = resolve(notes, doc, true)? else {
        return if op == "getOutlineStorage" {
            Ok(json!({}))
        } else {
            Err(PRIVATE)
        };
    };
    let key = format!("{note}:{doc}");
    if op == "removeOutlineStorage" {
        return remove(db, "outline", &key);
    }
    let write = op == "setOutlineStorage";
    let value = if write {
        args["val"].clone()
    } else {
        load(db, "outline", &key)?
    };
    let fields = value.as_object().ok_or(INVALID)?;
    if fields.is_empty() {
        if write {
            return remove(db, "outline", &key);
        }
        return Ok(value);
    }
    let ids = value["expandIds"].as_array().ok_or(INVALID)?;
    if fields.len() != 1 || ids.len() > 10000 {
        return Err(INVALID);
    }
    let mut expanded = Vec::new();
    for item in ids {
        let id = item.as_str().ok_or(INVALID)?;
        if resolve(notes, id, false)? == Some(note) {
            expanded.push(id)
        } else if write {
            return Err(PRIVATE);
        }
    }
    if write {
        save(db, "outline", &key, &value)?;
        Ok(Value::Null)
    } else {
        Ok(json!({"expandIds":expanded}))
    }
}

pub(super) fn backlink(
    notes: &Connection,
    db: &Connection,
    op: &str,
    args: &Value,
) -> Result<Value> {
    let key = args["key"].as_str().ok_or(INVALID)?.trim();
    let parts: Vec<_> = key.split(':').collect();
    let [
        "backlink",
        "pin" | "local" | "bottom" | "popover" | "mobile-dock",
        host,
    ] = parts.as_slice()
    else {
        return Err(INVALID);
    };
    let Some(note) = resolve(notes, host, false)? else {
        return if op == "getViewState" {
            Ok(json!({}))
        } else {
            Err(PRIVATE)
        };
    };
    let name = format!("{note}:{key}");
    if op == "removeViewState" {
        return remove(db, "view", &name);
    }
    let mut value = load(db, "view", &name)?;
    let data = value.as_object_mut().ok_or(INVALID)?;
    let mut stale = Vec::new();
    for (k, v) in data.iter() {
        if !field(notes, k, v)? {
            stale.push(k.clone())
        }
    }
    for k in stale {
        data.remove(&k);
    }
    if op == "getViewState" {
        return Ok(value);
    }
    let count = match args.get("values") {
        Some(v) => v.as_object().ok_or(INVALID)?.len(),
        None => 0,
    };
    let remove_keys = if args["removeKeys"].is_null() {
        &[][..]
    } else {
        args["removeKeys"].as_array().ok_or(INVALID)?.as_slice()
    };
    if count + remove_keys.len() > 1000
        || serde_json::to_vec(&json!({"values":args["values"],"removeKeys":args["removeKeys"]}))
            .map_err(|_| INVALID)?
            .len()
            > 256 * 1024
    {
        return Err(TOO_LARGE);
    }
    if let Some(map) = args["values"].as_object() {
        for (k, v) in map {
            if !field(notes, k, v)? {
                return Err(PRIVATE);
            }
            data.insert(k.clone(), v.clone());
        }
    }
    for k in remove_keys {
        let k = k.as_str().ok_or(INVALID)?;
        if k.trim().is_empty() || k.len() > 2048 {
            return Err(INVALID);
        }
        data.remove(k);
    }
    if data.len() > 10000 {
        return Err(TOO_LARGE);
    }
    if data.is_empty() {
        remove(db, "view", &name)?;
    } else {
        save(db, "view", &name, &value)?;
    }
    Ok(value)
}

// Only the original backlink service currently uses these endpoints.
// A view must not turn into a generic clipboard for arbitrary application data.
fn field(notes: &Connection, key: &str, value: &Value) -> Result<bool> {
    let block_type = |s: &str| {
        s.starts_with("Node") && s.len() <= 48 && s.bytes().all(|b| b.is_ascii_alphabetic())
    };
    if key.len() > 2048 {
        return Err(INVALID);
    }
    match key.split(':').collect::<Vec<_>>().as_slice() {
        ["section", "backlink" | "backmention"] if value.is_boolean() => Ok(true),
        ["item", "backlink" | "backmention", id] if value.is_boolean() => {
            Ok(resolve(notes, id, true)?.is_some())
        }
        ["type-fold-generation", node]
            if block_type(node) && value.as_u64().is_some_and(|n| n <= u32::MAX as u64) =>
        {
            Ok(true)
        }
        ["foldedBlockTypes"]
            if value.as_array().is_some_and(|a| {
                a.len() <= 64 && a.iter().all(|v| v.as_str().is_some_and(block_type))
            }) =>
        {
            Ok(true)
        }
        ["anchor", "global", sort]
            if sort.parse::<u8>().is_ok()
                && value.as_object().is_some_and(|v| v.len() == 2)
                && value["offset"].is_number() =>
        {
            Ok(resolve(notes, value["id"].as_str().ok_or(INVALID)?, false)?.is_some())
        }
        ["anchor", "bottom" | "backlink" | "backmention"] => anchor(notes, value),
        _ => Err(INVALID),
    }
}

fn anchor(notes: &Connection, v: &Value) -> Result<bool> {
    let Some(note) = resolve(notes, v["rootID"].as_str().ok_or(INVALID)?, true)? else {
        return Ok(false);
    };
    if !matches!(v["pane"].as_str(), Some("backlink" | "backmention"))
        || !v["queryKey"]
            .as_str()
            .is_some_and(|q| q.len() <= 8192 && !q.contains(['<', '>', '\0']))
        || !v["offset"].is_number()
    {
        return Err(INVALID);
    }
    for (k, value) in v.as_object().ok_or(INVALID)? {
        match k.as_str() {
            "rootID" | "pane" | "queryKey" | "offset" => (),
            "occurrenceID" => {
                if !value.as_str().is_some_and(|s| {
                    s.len() <= 256
                        && s.bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"-_:".contains(&b))
                }) {
                    return Err(INVALID);
                }
            }
            "blockID" | "previousBlockID" | "nextBlockID" => {
                let id = value.as_str().ok_or(INVALID)?;
                if !id.is_empty() && resolve(notes, id, false)? != Some(note) {
                    return Ok(false);
                }
            }
            _ => return Err(INVALID),
        }
    }
    Ok(true)
}
