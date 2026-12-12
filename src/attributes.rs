use crate::{Draft, Error, Result, Store, blocks};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};

#[derive(Debug, Serialize)]
pub struct Attributes {
    pub block: String,
    pub kind: String,
    pub preview: String,
    pub values: BTreeMap<String, String>,
}

#[derive(Debug, Deserialize)]
pub struct AttributePatch {
    pub block: String,
    pub values: BTreeMap<String, Option<String>>,
}

fn editable(key: &str) -> bool {
    if matches!(key, "name" | "alias" | "memo") {
        return true;
    }
    let Some(suffix) = key.strip_prefix("custom-") else {
        return false;
    };
    suffix.len() <= 128
        && suffix
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_lowercase)
        && suffix
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
        && ![
            "sy-",
            "dailynote-",
            "anki-",
            "riff-",
            "liandi-",
            "heading-",
            "reminder-",
            "av-",
        ]
        .iter()
        .any(|prefix| suffix.starts_with(prefix))
        && !matches!(suffix, "avs" | "data-assets" | "hidden")
}

// Native .sy Properties store Lute's escaped inline-attribute values.
fn decode(raw: &str) -> String {
    raw.replace("_esc_newline_", "\n")
        .replace("&#123;", "{")
        .replace("&#125;", "}")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#95;", "_")
        .replace("&amp;", "&")
}

fn encode(key: &str, value: &str) -> Result<String> {
    if value.len() > 65536
        || value
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
    {
        return Err(Error::Invalid("属性值过长或包含无效字符"));
    }
    let mut value = value.trim().replace("\r\n", "\n").replace('\r', "\n");
    if key == "alias" {
        let mut seen = HashSet::new();
        value = value
            .split(',')
            .map(str::trim)
            .filter(|part| !part.is_empty() && seen.insert(*part))
            .collect::<Vec<_>>()
            .join(",");
    }
    Ok(value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('{', "&#123;")
        .replace('}', "&#125;")
        .replace("_esc_newline_", "&#95;esc_newline_")
        .replace('\n', "_esc_newline_"))
}

fn preview(node: &Value) -> String {
    if node["Type"] == "NodeDocument" {
        return node["Properties"]["title"]
            .as_str()
            .unwrap_or_default()
            .chars()
            .take(60)
            .collect();
    }
    let mut next = node;
    loop {
        if let Some(text) = next["Data"]
            .as_str()
            .or_else(|| next["TextMarkTextContent"].as_str())
        {
            return text.chars().take(60).collect();
        }
        let Some(first) = next["Children"].get(0) else {
            return String::new();
        };
        next = first;
    }
}

fn collect(node: &Value, output: &mut Vec<Attributes>) {
    if let Some(id) = node["ID"].as_str().filter(|id| !id.is_empty()) {
        let mut values = BTreeMap::new();
        if let Some(props) = node["Properties"].as_object() {
            for (key, value) in props {
                if editable(key)
                    && let Some(s) = value.as_str()
                {
                    values.insert(key.clone(), decode(s));
                }
            }
        }
        output.push(Attributes {
            block: id.into(),
            kind: node["Type"].as_str().unwrap_or_default().into(),
            preview: preview(node),
            values,
        });
    }
    if let Some(children) = node["Children"].as_array() {
        for child in children {
            collect(child, output);
        }
    }
}

fn apply(
    node: &mut Value,
    edits: &BTreeMap<String, AttributePatch>,
    seen: &mut HashSet<String>,
    now: &str,
) -> Result<()> {
    if let Some(block) = node["ID"].as_str()
        && let Some(patch) = edits.get(block)
    {
        if !seen.insert(block.into()) {
            return Err(Error::Invalid("存在重复的块 ID"));
        }
        blocks::touch(node, now)?;
        let props = node["Properties"]
            .as_object_mut()
            .ok_or(Error::Invalid("无效的块属性"))?;
        for (name, raw) in &patch.values {
            if !editable(name) || props.get(name).is_some_and(|v| !v.is_string()) {
                return Err(Error::Invalid("此属性名无效或属于受保护的系统属性"));
            }
            let value = encode(name, raw.as_deref().unwrap_or_default())?;
            if value.is_empty() {
                props.remove(name);
            } else {
                props.insert(name.clone(), Value::String(value));
            }
        }
    }
    if let Some(children) = node.get_mut("Children").and_then(Value::as_array_mut) {
        for child in children {
            apply(child, edits, seen, now)?;
        }
    }
    Ok(())
}

impl Store {
    pub fn attributes(&self, id: i64, revision: i64) -> Result<Vec<Attributes>> {
        let root = self.document(id, revision)?;
        let mut output = vec![];
        collect(&root, &mut output);
        Ok(output)
    }
    pub fn save_attributes(
        &self,
        id: i64,
        revision: i64,
        changes: Vec<AttributePatch>,
    ) -> Result<i64> {
        let count: usize = changes.iter().map(|p| p.values.len()).sum();
        if count == 0 || count > 4096 {
            return Err(Error::Invalid("一次可修改 1 至 4096 个属性"));
        }
        let mut edits = BTreeMap::new();
        for patch in changes {
            if patch.block.is_empty()
                || patch.values.is_empty()
                || edits.insert(patch.block.clone(), patch).is_some()
            {
                return Err(Error::Invalid("属性修改目标无效或重复"));
            }
        }
        let tx = self.0.unchecked_transaction()?;
        let mut root = self.document(id, revision)?;
        let now = blocks::stamp(&tx)?;
        let mut seen = HashSet::new();
        apply(&mut root, &edits, &mut seen, &now)?;
        if seen.len() != edits.len() {
            return Err(Error::Invalid("目标块不存在"));
        }
        blocks::touch(&mut root, &now)?;
        let raw = root.to_string();
        if raw.len() > 32 * 1024 * 1024 {
            return Err(Error::Invalid("文档超过 32 MiB"));
        }
        let note = self.get(id)?;
        let next = self.write_revision(
            id,
            revision,
            Draft {
                title: note.title,
                body: note.body,
            },
            Some(raw),
        )?;
        tx.commit()?;
        Ok(next)
    }
}
