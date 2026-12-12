//! Bounded Markdown folder import and portable subtree export.
mod input;
mod output;
mod scan;
use crate::{Error, Result};
pub use input::Destination;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeSet;
const LARGE: Error =
    Error::Invalid("超过目录限制（500 篇、32 MiB 正文、128 MiB 附件、32 层目录），请缩小范围");
const STALE: Error = Error::Invalid("所选文件、笔记本、目录或文档已变化，请重新预览");
const PATH: Error =
    Error::Invalid("目录或链接路径不安全，请检查路径越界、隐藏目录、链接及文件类型");
const DUP: Error = Error::Invalid("存在重名、大小写冲突或重复文档，请先调整文件名或目标位置");
const FILE: usize = 32 << 20;
const TOTAL: usize = 128 << 20;

#[derive(Debug, Serialize, Default)]
pub struct Manifest {
    pub pages: Vec<Page>,
    pub files: Vec<Attachment>,
    pub links: usize,
    pub omitted: usize,
    pub token: String,
}
#[derive(Debug, Serialize)]
pub struct Page {
    pub title: String,
    pub path: String,
    pub depth: usize,
    pub synthetic: bool,
}
#[derive(Debug, Serialize)]
pub struct Attachment {
    pub path: String,
    pub page: usize,
    pub bytes: usize,
}
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Selection {
    pub token: String,
    pub files: Vec<usize>,
}
impl Manifest {
    fn selected(&self, choice: &Selection) -> Result<BTreeSet<usize>> {
        if choice.token != self.token || choice.files.len() > self.files.len() {
            return Err(STALE);
        }
        let mut seen = BTreeSet::new();
        let mut total = 0;
        for &i in &choice.files {
            if !seen.insert(i) {
                return Err(STALE);
            }
            let file = self.files.get(i).ok_or(STALE)?;
            total += file.bytes;
            if file.bytes > FILE || total > TOTAL {
                return Err(LARGE);
            }
        }
        Ok(seen)
    }
    fn add(&mut self, path: String, page: usize, bytes: usize) -> Result<usize> {
        if self.files.len() >= 2048 {
            return Err(LARGE);
        }
        let i = self.files.len();
        self.files.push(Attachment { path, page, bytes });
        Ok(i)
    }
}
fn suffix(path: &str) -> Option<String> {
    let ext = path.rsplit_once('.')?.1.to_ascii_lowercase();
    matches!(
        ext.as_str(),
        "png"
            | "jpg"
            | "jpeg"
            | "webp"
            | "bmp"
            | "avif"
            | "gif"
            | "pdf"
            | "txt"
            | "wav"
            | "mp3"
            | "ogg"
            | "oga"
            | "aac"
            | "m4a"
            | "flac"
            | "mp4"
            | "webm"
            | "weba"
            | "mkv"
            | "mov"
            | "docx"
            | "xlsx"
            | "pptx"
            | "csv"
            | "zip"
    )
    .then_some(ext)
}
fn children(n: &Value) -> &[Value] {
    n["Children"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
}
fn caption(n: &Value) -> String {
    if let Some(s) = n["TextMarkTextContent"].as_str() {
        return crate::siyuan::decode_entities(s);
    }
    if let Some(s) = n["Data"].as_str()
        && n["Type"] != "NodeImage"
    {
        return s.into();
    }
    children(n)
        .iter()
        .filter(|v| {
            matches!(
                v["Type"].as_str(),
                Some("NodeLinkText" | "NodeText" | "NodeTextMark")
            )
        })
        .map(caption)
        .collect()
}
fn inert(n: &mut Value) {
    let text = caption(n);
    *n = json!({"Type":"NodeText","Data":if text.is_empty(){"[链接]"}else{&text}});
}
fn destination(n: &Value) -> Option<&str> {
    match n["Type"].as_str()? {
        "NodeLink" | "NodeImage" => {
            children(n).iter().find(|c| c["Type"] == "NodeLinkDest")?["Data"].as_str()
        }
        "NodeTextMark" => n["TextMarkAHref"].as_str(),
        _ => None,
    }
}
fn set_destination(n: &mut Value, to: &str) {
    if n["Type"] == "NodeTextMark" {
        n["TextMarkAHref"] = json!(to);
    } else if let Some(dest) = n["Children"]
        .as_array_mut()
        .and_then(|a| a.iter_mut().find(|v| v["Type"] == "NodeLinkDest"))
    {
        dest["Data"] = json!(to)
    }
}
fn remote(s: &str) -> bool {
    s.starts_with("https://") || s.starts_with("http://") || s.starts_with("mailto:")
}
fn encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_./~".contains(&b) {
            out.push(b as char)
        } else {
            out.push_str(&format!("%{b:02X}"))
        }
    }
    out
}
