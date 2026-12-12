use super::*;

const TYPES: &str = "mathBlock table blockquote superBlock paragraph document heading list listItem codeBlock htmlBlock embedBlock databaseBlock audioBlock videoBlock iframeBlock widgetBlock callout tabs tabItem";
const REPLACE: &str = "text imgText imgTitle imgSrc aText aTitle aHref code em strong inlineMath inlineMemo blockRef fileAnnotationRef kbd mark s sub sup tag u docTitle codeBlock mathBlock htmlBlock";
const KIND: &str = "criterion";

pub(super) fn call(notes: &Connection, db: &Connection, op: &str, args: &Value) -> Result<Value> {
    match op {
        "getCriteria" => {
            let mut stmt = db.prepare(
                "SELECT key,val FROM stored WHERE kind='criterion' ORDER BY seq LIMIT 512",
            )?;
            let mut rows = stmt.query([])?;
            let mut items = Vec::new();
            while let Some(row) = rows.next()? {
                let text: String = row.get(1)?;
                if text.len() > 64 * 1024 {
                    return Err(TOO_LARGE);
                }
                let stored: Value = serde_json::from_str(&text).map_err(|_| INVALID)?;
                let safe = criterion(&stored)?;
                if stored != safe || safe["name"] != row.get::<_, String>(0)? {
                    return Err(INVALID);
                }
                if accessible(notes, &safe["idPath"])? {
                    items.push(safe)
                }
            }
            Ok(Value::Array(items))
        }
        "removeCriterion" => {
            let key = args["name"].as_str().ok_or(INVALID)?.trim();
            if key.is_empty() || key.len() > 512 {
                return Err(INVALID);
            }
            protect_hidden(notes, db, key)?;
            remove(db, KIND, key)
        }
        _ => {
            let value = criterion(&args["criterion"])?;
            if !accessible(notes, &value["idPath"])? {
                return Err(PRIVATE);
            }
            if serde_json::to_vec(&value).map_err(|_| INVALID)?.len() > 64 * 1024 {
                return Err(TOO_LARGE);
            }
            let key = value["name"].as_str().ok_or(INVALID)?;
            protect_hidden(notes, db, key)?;
            save(db, KIND, key, &value)?;
            Ok(Value::Null)
        }
    }
}

// A hidden criterion is absent from the UI. Do not overwrite it by
// accident when the user saves a new preset with the same name.
fn protect_hidden(notes: &Connection, db: &Connection, key: &str) -> Result<()> {
    let old = load(db, KIND, key)?;
    if !accessible(notes, &old["idPath"])? {
        return Err(PRIVATE);
    }
    Ok(())
}

fn accessible(notes: &Connection, paths: &Value) -> Result<bool> {
    if paths.is_null() {
        return Ok(true);
    }
    let paths = paths.as_array().ok_or(INVALID)?;
    if paths.len() > 64 {
        return Err(TOO_LARGE);
    }
    for path in paths {
        let path = path.as_str().ok_or(INVALID)?;
        let mut parts = path.strip_suffix(".sy").unwrap_or(path).split('/');
        let folder = parts.next().ok_or(INVALID)?;
        if !valid(folder) {
            return Err(INVALID);
        }
        let mut books = notes.prepare_cached("SELECT id FROM books WHERE source_path=? LIMIT 2")?;
        let mut rows = books.query([folder])?;
        let Some(row) = rows.next()? else {
            return Ok(false);
        };
        let book: i64 = row.get(0)?;
        if rows.next()?.is_some() {
            return Ok(false);
        }
        let mut parent: Option<i64> = None;
        for (depth, id) in parts.enumerate() {
            if depth >= 64 || !valid(id) {
                return Err(INVALID);
            }
            let Some(note) = resolve(notes, id, true)? else {
                return Ok(false);
            };
            if !notes.query_row(
                "SELECT book=? AND parent IS ? FROM notes WHERE id=?",
                params![book, parent, note],
                |r| r.get::<_, bool>(0),
            )? {
                return Ok(false);
            }
            parent = Some(note);
        }
    }
    Ok(true)
}

fn criterion(c: &Value) -> Result<Value> {
    if c.is_null() {
        return Err(Error::Invalid("Field [criterion] is required"));
    }
    if !c.is_object() {
        return Err(INVALID);
    }
    let mut result =
        json!({"idPath":c["idPath"],"subTypes":{"heading":null,"list":null,"listItem":null}});
    for field in ["name", "hPath", "k", "r"] {
        let text = if c[field].is_null() {
            ""
        } else {
            c[field].as_str().ok_or(INVALID)?
        };
        if text.len() > 8192
            || text.contains('\0')
            || (field == "name"
                && (text.trim().is_empty() || text.len() > 512 || text.trim() != text))
        {
            return Err(INVALID);
        }
        result[field] = json!(text);
    }
    for field in ["sort", "group", "method"] {
        let v = if c[field].is_null() {
            0
        } else {
            c[field].as_i64().ok_or(INVALID)?
        };
        let ok = match field {
            "sort" => (0..=7).contains(&v),
            "group" => matches!(v, 0 | 1),
            _ => matches!(v, 0 | 1 | 3),
        };
        if !ok {
            return Err(INVALID);
        }
        result[field] = json!(v);
    }
    result["hasReplace"] = json!(boolean(&c["hasReplace"])?);
    for (key, defaults) in [("types", TYPES), ("replaceTypes", REPLACE)] {
        let input = &c[key];
        if input.is_null() {
            result[key] = Value::Null;
            continue;
        }
        if !input.is_object() {
            return Err(INVALID);
        }
        let mut out = json!({});
        for name in defaults.split_whitespace() {
            out[name] = json!(boolean(&input[name])?)
        }
        if key == "types" {
            for name in ["mindmap", "mindmapItem", "customBlock"] {
                if !input[name].is_null() {
                    out[name] = json!(boolean(&input[name])?)
                }
            }
        }
        result[key] = out;
    }
    let subtypes = &c["subTypes"];
    if !subtypes.is_null() && !subtypes.is_object() {
        return Err(INVALID);
    }
    for kind in ["heading", "list", "listItem"] {
        if subtypes[kind].is_null() {
            continue;
        }
        let keys = subtypes[kind].as_object().ok_or(INVALID)?;
        if keys.len() > 32
            || keys.iter().any(|(k, v)| {
                k.is_empty()
                    || k.len() > 32
                    || !k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                    || matches!(k.as_str(), "constructor" | "prototype")
                    || !v.is_boolean()
            })
        {
            return Err(INVALID);
        }
        result["subTypes"][kind] = subtypes[kind].clone();
    }
    Ok(result)
}

fn boolean(v: &Value) -> Result<bool> {
    if v.is_null() {
        Ok(false)
    } else {
        v.as_bool().ok_or(INVALID)
    }
}
