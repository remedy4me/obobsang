//! Narrow live source edits. The host, content IDs, hidden attributes,
//! opening and closing markers come from the stored document, never the UI.
use crate::{Error, Result, blocks, paragraph};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashSet;

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Source {
    Code { text: String, language: String },
    Math { text: String },
}
const BAD: Error = Error::Invalid("代码或公式的结构、标记、块 ID 或属性不支持原位修改");
const CODE: Error = Error::Invalid("代码最多 256 KiB，语言需为普通代码语言，不支持图表");
fn field<'a>(n: &'a Value, k: &str) -> Result<&'a str> {
    match n.get(k) {
        None => Ok(""),
        Some(v) => v.as_str().ok_or(BAD),
    }
}
fn clean(s: &str) -> String {
    s.replace("\r\n", "\n").replace('\r', "\n")
}
fn language(s: &str) -> Result<()> {
    if s.len() > 40
        || !s
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_+#.-".contains(&c))
        || matches!(
            s.to_ascii_lowercase().as_str(),
            "mermaid"
                | "echarts"
                | "graphviz"
                | "flowchart"
                | "mindmap"
                | "plantuml"
                | "abc"
                | "infographic"
        )
    {
        return Err(CODE);
    }
    Ok(())
}

fn code_fence(n: &Value, parts: &[Value]) -> Result<(u8, usize)> {
    let open = field(&parts[0], "Data")?;
    let close = field(&parts[3], "Data")?;
    let c = open.bytes().next().unwrap_or(b'`');
    let len = if open.is_empty() { 3 } else { open.len() };
    if !matches!(c, b'`' | b'~')
        || !(3..=4096).contains(&len)
        || !open.bytes().all(|v| v == c)
        || open != close
        || n.get("IsFencedCodeBlock").is_some_and(|v| v != true)
        || n.get("CodeBlockFenceChar")
            .is_some_and(|v| v.as_u64() != Some(c.into()))
        || [n, &parts[0], &parts[3]].iter().any(|x| {
            x.get("CodeBlockFenceLen")
                .is_some_and(|v| v.as_u64() != Some(len as u64))
        })
        || ["CodeBlockOpenFence", "CodeBlockCloseFence"]
            .iter()
            .any(|k| n.get(k).is_some_and(|v| v != &STANDARD.encode(open)))
    {
        return Err(BAD);
    }
    Ok((c, len))
}

fn identity<'a>(n: &'a Value, ids: &mut HashSet<&'a str>) -> Result<()> {
    let id = paragraph::identity(n)?;
    if !ids.insert(id) || n["Properties"]["heading-fold"] == "1" {
        return Err(BAD);
    }
    Ok(())
}
fn anchor<'a>(root: &'a Value, path: &[usize]) -> Result<&'a Value> {
    let (&last, scope) = path.split_last().ok_or(BAD)?;
    if path.len() > 63 || root["Type"] != "NodeDocument" {
        return Err(BAD);
    }
    let mut ids = HashSet::new();
    let mut parent = root;
    for &i in scope {
        let n = parent["Children"].get(i).ok_or(BAD)?;
        paragraph::container(parent, n)?;
        identity(n, &mut ids)?;
        parent = n;
    }
    if parent["Type"] == "NodeList"
        || parent["Children"]
            .get(last.saturating_add(1))
            .is_some_and(|n| {
                matches!(
                    n["Type"].as_str(),
                    Some("NodeKramdownBlockIAL" | "NodeKramdownSpanIAL")
                )
            })
    {
        return Err(BAD);
    }
    let n = parent["Children"].get(last).ok_or(BAD)?;
    identity(n, &mut ids)?;
    let content = match n["Type"].as_str() {
        Some("NodeCodeBlock") => 2,
        Some("NodeMathBlock") => 1,
        _ => return Err(BAD),
    };
    if !field(n, "Data")?.is_empty() {
        return Err(BAD);
    }
    for (i, part) in n["Children"].as_array().ok_or(BAD)?.iter().enumerate() {
        if !part.is_object()
            || !part["Children"].is_null()
                && !part["Children"].as_array().is_some_and(Vec::is_empty)
            || part.get("TableCellRich").is_some()
        {
            return Err(BAD);
        }
        if part.get("ID").is_some() {
            if i != content {
                return Err(BAD);
            }
            identity(part, &mut ids)?;
        } else if part["Properties"].get("id").is_some() {
            return Err(BAD);
        }
    }
    if paragraph::occurrences(root, &ids) != ids.len() {
        return Err(BAD);
    }
    Ok(n)
}
impl Source {
    fn read(n: &Value) -> Result<Self> {
        let a = n["Children"].as_array().ok_or(BAD)?;
        match n["Type"].as_str() {
            Some("NodeCodeBlock")
                if a.len() == 4
                    && a[0]["Type"] == "NodeCodeBlockFenceOpenMarker"
                    && a[1]["Type"] == "NodeCodeBlockFenceInfoMarker"
                    && a[2]["Type"] == "NodeCodeBlockCode"
                    && a[3]["Type"] == "NodeCodeBlockFenceCloseMarker" =>
            {
                code_fence(n, a)?;
                let encoded = field(&a[1], "CodeBlockInfo")?;
                if encoded.len() > 56 || n.get("CodeBlockInfo").is_some_and(|v| v != encoded) {
                    return Err(BAD);
                }
                let lang = String::from_utf8(STANDARD.decode(encoded).map_err(|_| BAD)?)
                    .map_err(|_| BAD)?;
                language(&lang)?;
                let text = clean(field(&a[2], "Data")?);
                if text.len() > 256 * 1024 {
                    return Err(CODE);
                }
                Ok(Self::Code {
                    text,
                    language: lang,
                })
            }
            Some("NodeMathBlock")
                if a.len() == 3
                    && a[0]["Type"] == "NodeMathBlockOpenMarker"
                    && a[1]["Type"] == "NodeMathBlockContent"
                    && a[2]["Type"] == "NodeMathBlockCloseMarker" =>
            {
                let text = clean(field(&a[1], "Data")?);
                if text.len() > 32768 {
                    return Err(BAD);
                }
                Ok(Self::Math { text })
            }
            _ => Err(BAD),
        }
    }
    pub(crate) fn verify(
        &self,
        root: &Value,
        path: &[usize],
        expected: Option<&str>,
    ) -> Result<String> {
        let n = anchor(root, path)?;
        let id = n["ID"].as_str().ok_or(BAD)?;
        if expected.is_some_and(|s| s != id) || self != &Self::read(n)? {
            return Err(BAD);
        }
        Ok(id.to_owned())
    }
    pub(crate) fn apply(
        self,
        root: &mut Value,
        path: &[usize],
        expected: Option<&str>,
        inserted: &[String],
        now: &str,
    ) -> Result<()> {
        let n = anchor(root, path)?;
        let id = n["ID"].as_str().ok_or(BAD)?;
        if !expected.map_or_else(|| inserted.iter().any(|s| s == id), |s| s == id) {
            return Err(BAD);
        }
        let old = Self::read(n)?;
        let block = paragraph::touch_path(root, path, now)?;
        match (self, old) {
            (Self::Math { text }, Self::Math { .. }) => {
                let body = &mut block["Children"][1];
                body["Data"] = json!(crate::math_edit::formula(&text, false)?);
                blocks::touch(body, now)
            }
            (
                Self::Code {
                    text,
                    language: lang,
                },
                Self::Code {
                    language: old_lang, ..
                },
            ) => {
                language(&lang)?;
                if text.len() > 256 * 1024
                    || text
                        .chars()
                        .any(|c| c.is_control() && !matches!(c, '\n' | '\t' | '\r'))
                {
                    return Err(CODE);
                }
                let (c, len) = code_fence(block, block["Children"].as_array().ok_or(BAD)?)?;
                let needed = text
                    .as_bytes()
                    .split(|b| *b != c)
                    .map(<[u8]>::len)
                    .max()
                    .unwrap_or(0)
                    + 1;
                if needed > 4096 {
                    return Err(CODE);
                }
                if needed > len {
                    let fence = (c as char).to_string().repeat(needed);
                    for k in ["CodeBlockOpenFence", "CodeBlockCloseFence"] {
                        if block.get(k).is_some() {
                            block[k] = json!(STANDARD.encode(&fence));
                        }
                    }
                    if block.get("CodeBlockFenceLen").is_some() {
                        block["CodeBlockFenceLen"] = json!(needed);
                    }
                    for i in [0, 3] {
                        let marker = &mut block["Children"][i];
                        marker["Data"] = json!(fence);
                        if marker.get("CodeBlockFenceLen").is_some() {
                            marker["CodeBlockFenceLen"] = json!(needed);
                        }
                    }
                }
                if lang != old_lang {
                    let info = STANDARD.encode(lang);
                    if block.get("CodeBlockInfo").is_some() {
                        block["CodeBlockInfo"] = json!(info);
                    }
                    block["Children"][1]["CodeBlockInfo"] = json!(info);
                }
                let body = &mut block["Children"][2];
                body["Data"] = json!(clean(&text));
                blocks::touch(body, now)
            }
            _ => Err(BAD),
        }
    }
}
