//! Edit only simple leaves of a Spec 7 title. All indices refer to the
//! original array, including when an earlier edit deletes a segment.
use crate::{Draft, Error, Result, Store, blocks, rich_title, siyuan};
use rusqlite::{Transaction, TransactionBehavior};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json, value::RawValue};

#[derive(Debug, Serialize)]
pub struct TitlePart {
    pub index: usize,
    pub text: String,
    pub styles: Vec<String>,
    pub editable: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TitleEdit {
    pub index: Option<usize>,
    pub text: String,
    pub styles: Vec<String>,
}

fn invalid() -> Error {
    Error::Invalid("标题片段、文字或样式无效，公式、引用和其他复杂片段只能读取")
}

fn valid_styles(styles: &[String]) -> bool {
    styles.len() <= 6
        && styles.iter().enumerate().all(|(i, style)| {
            matches!(
                style.as_str(),
                "strong" | "em" | "u" | "s" | "code" | "mark"
            ) && !styles[..i].contains(style)
        })
}

fn part(index: usize, node: &Value) -> TitlePart {
    let mut text = String::new();
    rich_title::summarize(node, &mut text);
    let styles: Vec<String> = node["TextMarkType"]
        .as_str()
        .unwrap_or_default()
        .split_whitespace()
        .map(str::to_owned)
        .collect();
    // Properties is an opaque string map. Changing the text or mark kind
    // preserves it. Never reinterpret a special mark as mere formatting.
    let editable = node.as_object().is_some_and(|obj| {
        let marked = node["Type"] == "NodeTextMark";
        let simple = if marked {
            !styles.is_empty() && valid_styles(&styles)
        } else {
            node["Type"] == "NodeText"
        };
        simple
            && obj.keys().all(|key| match key.as_str() {
                "Type" | "Properties" => true,
                "Children" => node[key].as_array().is_some_and(Vec::is_empty),
                "Data" => !marked,
                "TextMarkTextContent" | "TextMarkType" => marked,
                _ => false,
            })
    });
    TitlePart {
        index,
        text,
        styles,
        editable,
    }
}

fn replacement(mut node: Value, edit: TitleEdit) -> Result<String> {
    let fields = node.as_object_mut().ok_or_else(invalid)?;
    if edit.styles.is_empty() {
        fields.remove("TextMarkType");
        fields.remove("TextMarkTextContent");
        fields.insert("Type".into(), json!("NodeText"));
        fields.insert("Data".into(), Value::String(edit.text));
    } else {
        fields.remove("Data");
        fields.insert("Type".into(), json!("NodeTextMark"));
        fields.insert("TextMarkType".into(), Value::String(edit.styles.join(" ")));
        // TextMarkTextContent stores HTML text. NodeText.Data is literal.
        let text = edit
            .text
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;");
        fields.insert("TextMarkTextContent".into(), Value::String(text));
    }
    Ok(node.to_string())
}

fn apply(root: &mut Value, nodes: Vec<Value>, edits: Vec<TitleEdit>) -> Result<String> {
    // Keep each untouched source slice, even its whitespace and escape spelling.
    let mut source: Vec<String> = if let Some(content) = root["DocumentTitle"]["content"].as_str() {
        serde_json::from_str::<Vec<&RawValue>>(content)
            .map_err(|_| invalid())?
            .into_iter()
            .map(|raw| raw.get().to_owned())
            .collect()
    } else {
        nodes.iter().map(Value::to_string).collect()
    };
    let mut seen = vec![false; nodes.len()];
    for edit in edits {
        if !valid_styles(&edit.styles)
            || edit.text.len() > 4096
            || edit.text.contains(['\0', '\r', '\n'])
        {
            return Err(invalid());
        }
        if let Some(index) = edit.index {
            let original = nodes.get(index).ok_or_else(invalid)?;
            let old = part(index, original);
            if seen[index] || !old.editable {
                return Err(invalid());
            }
            seen[index] = true;
            if edit.text.is_empty() {
                source[index].clear();
            } else if edit.text != old.text || edit.styles != old.styles {
                source[index] = replacement(original.clone(), edit)?;
            }
        } else if edit.text.is_empty() {
            return Err(invalid());
        } else {
            source.push(replacement(json!({}), edit)?);
        }
    }
    source.retain(|raw| !raw.is_empty());
    let content = format!("[{}]", source.join(","));
    root["Spec"] = json!("7");
    root["DocumentTitle"] = json!({"spec":1,"format":"inline-ast","content":content});
    let rich = rich_title::read(root)?.ok_or_else(invalid)?;
    // Mirror PlainDocumentTitle only if the text can round-trip losslessly.
    // Retain rich source for attributes, line breaks and caret placeholders.
    let plain = rich.nodes.iter().all(|node| {
        node["Type"] == "NodeText"
            && node.as_object().is_some_and(|fields| {
                fields.iter().all(|(key, value)| match key.as_str() {
                    "Type" | "Data" => true,
                    "Properties" => value.as_object().is_some_and(serde_json::Map::is_empty),
                    "Children" => value.as_array().is_some_and(Vec::is_empty),
                    _ => false,
                })
            })
            && !node["Data"]
                .as_str()
                .unwrap_or_default()
                .contains(['\r', '\n', '\u{200b}'])
    });
    if plain {
        root.as_object_mut()
            .ok_or_else(invalid)?
            .remove("DocumentTitle");
        // A prior rich source may have had an empty projection without being
        // empty, e.g. an image with no alt text.
        if rich.text.is_empty() {
            root["Properties"]["custom-sy-title-empty"] = json!("true");
        } else if let Some(properties) = root["Properties"].as_object_mut() {
            properties.remove("custom-sy-title-empty");
        }
    }
    siyuan::write_title(root, &rich.text)?;
    Ok(rich.text)
}

impl Store {
    fn title_source(&self, id: i64, revision: i64) -> Result<(Value, Vec<Value>)> {
        // document() can materialize a plain Markdown note during a read.
        // This editor must never convert an unstructured note implicitly.
        let (raw, title, current, trash): (Option<String>, String, i64, bool) = self.0.query_row(
            "SELECT structure,title,revision,trash FROM notes WHERE id=?",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )?;
        if current != revision || trash {
            return Err(Error::Conflict);
        }
        let raw = raw.ok_or(Error::Invalid("请先切换为结构化笔记再编辑标题"))?;
        let root: Value =
            serde_json::from_str(raw.trim_start_matches('\u{feff}')).map_err(|_| invalid())?;
        if root["Type"] != "NodeDocument"
            || !matches!(
                root["Spec"].as_str(),
                Some("2" | "3" | "4" | "5" | "6" | "7")
            )
            || (!root["Properties"].is_null() && !root["Properties"].is_object())
            || !root["Children"].is_array()
        {
            return Err(invalid());
        }
        let nodes = if let Some(rich) = rich_title::parse_source(&raw)? {
            rich.nodes
        } else {
            let text = if root["Properties"]["custom-sy-title-empty"] == "true" {
                String::new()
            } else {
                title
            };
            vec![json!({"Type":"NodeText","Data":text})]
        };
        Ok((root, nodes))
    }

    pub fn title_parts(&self, id: i64, revision: i64) -> Result<Vec<TitlePart>> {
        let (_, nodes) = self.title_source(id, revision)?;
        Ok(nodes
            .iter()
            .enumerate()
            .map(|(index, node)| part(index, node))
            .collect())
    }

    pub fn edit_title(&mut self, id: i64, revision: i64, edits: Vec<TitleEdit>) -> Result<i64> {
        if edits.is_empty()
            || edits.len() > 8192
            || edits.iter().map(|edit| edit.text.len()).sum::<usize>() > 1 << 20
        {
            return Err(invalid());
        }
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        let (mut root, nodes) = self.title_source(id, revision)?;
        let title = apply(&mut root, nodes, edits)?;
        self.sync_notebook_title(id, revision, &title, &mut root)?;
        blocks::touch(&mut root, &blocks::stamp(&tx)?)?;
        // Do not regenerate the Markdown projection during a title-only edit.
        let body = tx.query_row("SELECT body FROM notes WHERE id=?", [id], |r| r.get(0))?;
        let revision =
            self.write_revision(id, revision, Draft { title, body }, Some(root.to_string()))?;
        tx.commit()?;
        Ok(revision)
    }
}
