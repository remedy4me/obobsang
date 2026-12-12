use super::*;
use crate::api::docs::{go_json, rich_revision};
use serde::Serialize;

pub(super) fn revision(doc: &Value, text: &str) -> Result<String> {
    if let Some(rich) = crate::rich_title::read(doc)? {
        for node in rich.nodes {
            match node["Type"].as_str() {
                Some("NodeText") => keys(&node, &["Type", "Data"])?,
                Some("NodeBackslash")
                    if node["Data"] == "span" && node["Children"][0]["Type"] == "NodeText" =>
                {
                    keys(&node, &["Type", "Data", "Children"])?;
                    keys(&node["Children"][0], &["Type", "Data"])?;
                    if !punctuation(required_string(&node["Children"][0], "Data")?) {
                        return Err(UNSUPPORTED);
                    }
                }
                Some("NodeTextMark") if style(required_string(&node, "TextMarkType")?) => {
                    keys(&node, &["Type", "TextMarkType", "TextMarkTextContent"])?
                }
                _ => return Err(UNSUPPORTED),
            }
        }
        return rich_revision(&doc["DocumentTitle"]);
    }
    #[derive(Serialize)]
    struct Plain<'a> {
        format: &'static str,
        text: &'a str,
        empty: bool,
    }
    crate::api::docs::revision(&Plain {
        format: "plain",
        text,
        empty: doc["Properties"]["custom-sy-title-empty"] == "true",
    })
}

fn punctuation(value: &str) -> bool {
    value.len() == 1 && value.as_bytes()[0].is_ascii_punctuation()
}

fn style(kind: &str) -> bool {
    !kind.is_empty()
        && kind
            .split(' ')
            .all(|s| matches!(s, "strong" | "em" | "u" | "s" | "code" | "mark"))
}

fn replace(doc: &mut Value, dom: &str) -> Result<String> {
    // Keep Go ast.Node field order, including Children before Type for
    // escaped punctuation emitted by prepareDocumentTitleInitialDOM.
    #[derive(Serialize)]
    #[serde(untagged, rename_all_fields = "PascalCase")]
    enum Leaf {
        Text {
            #[serde(rename = "Type")]
            node: &'static str,
            data: String,
        },
        Escape {
            children: [Box<Leaf>; 1],
            #[serde(rename = "Type")]
            node: &'static str,
            data: &'static str,
        },
        Mark {
            #[serde(rename = "Type")]
            node: &'static str,
            text_mark_type: String,
            text_mark_text_content: String,
        },
    }
    let plain = |data| Leaf::Text {
        node: "NodeText",
        data,
    };
    let mut text = String::new();
    let mut rich = false;
    let mut parts = Vec::new();
    for (kind, value) in block_dom::read::renderer_title(dom)? {
        text.push_str(&value);
        parts.push(if kind.is_empty() {
            plain(value)
        } else if kind == "backslash" && punctuation(&value) {
            rich = true;
            Leaf::Escape {
                children: [Box::new(plain(value))],
                node: "NodeBackslash",
                data: "span",
            }
        } else if style(&kind) && !value.is_empty() && value.trim() == value {
            rich = true;
            Leaf::Mark {
                node: "NodeTextMark",
                text_mark_type: kind,
                text_mark_text_content: siyuan::encode_mark(&value),
            }
        } else {
            return Err(UNSUPPORTED);
        });
    }
    if !rich && text.trim().is_empty() {
        text.clear()
    }
    if !matches!(
        doc["Spec"].as_str(),
        Some("2" | "3" | "4" | "5" | "6" | "7")
    ) || text.len() > 4096
    {
        return Err(UNSUPPORTED);
    }
    if rich {
        doc["Spec"] = json!("7");
        doc["DocumentTitle"] = json!({"spec":1,"format":"inline-ast","content":go_json(&parts)?});
    } else {
        doc.as_object_mut().ok_or(BAD)?.remove("DocumentTitle");
    }
    siyuan::write_title(doc, &text)?;
    Ok(text)
}

pub(super) fn execute(
    store: &Store,
    bound: Option<i64>,
    items: &[Value],
    expected: i64,
    ts: u64,
) -> Result<(Value, i64)> {
    let [item] = items else {
        return Err(UNSUPPORTED);
    };
    keys(item, &["doOperations", "undoOperations", "timestamp"])?;
    if !item["undoOperations"].is_null() {
        return Err(UNSUPPORTED);
    }
    let [op] = item["doOperations"].as_array().ok_or(BAD)?.as_slice() else {
        return Err(UNSUPPORTED);
    };
    keys(op, &["action", "id", "data"])?;
    let key = native(required_string(op, "id")?)?;
    let data = &op["data"];
    keys(data, &["blockDOM", "expectedRevision"])?;
    let dom = required_string(data, "blockDOM")?;
    let old = required_string(data, "expectedRevision")?;
    let tx = Transaction::new_unchecked(&store.0, TransactionBehavior::Immediate)?;
    let row = owner(&tx, key)?;
    let note = store.get(row)?;
    if bound.is_some_and(|r| r != row)
        || note.revision != expected
        || note.notebook_document
        || note.trash
        || !note.structured
    {
        return Err(Error::Conflict);
    }
    let mut root = raw_document(&tx, row)?;
    if id(&root) != key || protected(&root) {
        return Err(UNSUPPORTED);
    }
    if revision(&root, &note.title)? != old {
        return Err(Error::Api {
            code: -409,
            msg: "文档标题已变化，请重新加载".into(),
            data: Value::Null,
        });
    }
    let text = replace(&mut root, dom)?;
    let new = revision(&root, &text)?;
    let mut forward =
        blocks::transaction(true, String::new(), key, "", "", "")[0]["doOperations"][0].take();
    forward["action"] = json!("setDocTitle");
    forward["data"] = data.clone();
    forward["retData"] = json!(new);
    let mut next = expected;
    let mut reverse = Value::Null;
    if new != old {
        touch(&mut root, &stamp(&tx)?)?;
        let raw = root.to_string();
        let (_, draft) = siyuan::parse(&raw)?;
        if draft.title != text || draft.body != note.body {
            return Err(UNSUPPORTED);
        }
        next = store.write_revision(row, expected, draft, Some(raw))?;
        let mut undo = forward.clone();
        undo["retData"] = json!(old);
        reverse = json!([undo]);
    }
    let batch = [json!({"timestamp":ts,"doOperations":[forward],"undoOperations":reverse})];
    if next != expected {
        history::record(&tx, row, expected, next, &batch)?
    }
    tx.commit()?;
    Ok((json!({"code":0,"msg":"","data":batch}), next))
}
