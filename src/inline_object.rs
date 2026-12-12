//! Narrow live commands for atomic marks. The client may propose fields
//! but never a native node, raw HTML, an IAL, dates or an owner identity.
use crate::{Error, Result, api, block_dom::dates, blocks, format, paragraph, siyuan, tags};
use rusqlite::Connection;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashSet;
use url::Url;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Patch {
    pub(crate) parent: Vec<usize>,
    index: usize,
    offset: Option<usize>,
    old: Option<String>,
    value: Object,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Object {
    Formula {
        text: String,
    },
    Reference {
        target: String,
        subtype: String,
        text: String,
    },
    Tag {
        text: String,
    },
    Link {
        href: String,
        title: String,
        text: String,
    },
    Text {
        text: String,
    },
    Remove,
}

const BAD: Error = Error::Invalid(
    "请选择普通文字或完整的简单引用、标签、链接或公式。带样式和属性的对象不能直接覆盖",
);
const DEST: Error = Error::Invalid("目标块不存在、ID 重复或不属于当前工作空间，请重新选择");
const LABEL: Error = Error::Invalid("文字不能为空，不能含控制字符，且不能超过 4096 字节");
const URL: Error = Error::Invalid("请输入有效的 http、https、mailto 或思源块链接");

fn link(href: &str) -> bool {
    if href.len() > 8192
        || href.contains(['\\', '<', '>', '"'])
        || href.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return false;
    }
    if let Some(id) = href.strip_prefix("siyuan://blocks/") {
        return api::valid(id);
    }
    let Ok(url) = Url::parse(href) else {
        return false;
    };
    if href.starts_with("mailto:") {
        return !url.path().is_empty();
    }
    (href.starts_with("https://") || href.starts_with("http://"))
        && url.has_host()
        && url.username().is_empty()
        && url.password().is_none()
}

fn check_target(
    db: &Connection,
    from: i64,
    root: &Value,
    source: &Value,
    target: &str,
) -> Result<()> {
    if !api::valid(target) || source["ID"] == target || root["ID"] == target {
        return Err(DEST);
    }
    let mut stmt = db.prepare_cached(
        "SELECT n.id FROM source_blocks s JOIN notes n ON n.id=s.note
        JOIN books b ON b.id=n.book JOIN notes o ON o.id=?1 JOIN books ob ON ob.id=o.book
        WHERE s.block=?2 AND n.trash=0 AND b.workspace IS ob.workspace LIMIT 2",
    )?;
    let owners = stmt
        .query_map((from, target), |r| r.get::<_, i64>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let [owner] = owners.as_slice() else {
        return Err(DEST);
    };
    let doc;
    let tree = if *owner == from {
        root
    } else {
        let raw: Option<String> =
            db.query_row("SELECT structure FROM notes WHERE id=?", [owner], |r| {
                r.get(0)
            })?;
        doc = serde_json::from_str(raw.as_deref().ok_or(DEST)?.trim_start_matches('\u{feff}'))
            .map_err(|_| DEST)?;
        &doc
    };
    if paragraph::occurrences(tree, &HashSet::from([target])) != 1 {
        return Err(DEST);
    }
    let mut stack = vec![tree];
    while let Some(n) = stack.pop() {
        if n["ID"] == target && blocks::is_block(n) {
            return Ok(());
        }
        if let Some(children) = n["Children"].as_array() {
            stack.extend(children)
        }
    }
    Err(DEST)
}
fn editable(n: &Value, style: &str) -> bool {
    if style == "inline-math" {
        return n["Type"] == "NodeTextMark"
            && n["TextMarkType"] == style
            && n["TextMarkInlineMathContent"].is_string()
            && n.as_object().is_some_and(|m| m.len() == 3);
    }
    if n["Type"] != "NodeTextMark"
        || n["TextMarkType"] != style
        || !n["TextMarkTextContent"].is_string()
    {
        return false;
    }
    let allowed: &[&str] = match style {
        "block-ref"
            if n["TextMarkBlockRefID"].as_str().is_some_and(api::valid)
                && matches!(n["TextMarkBlockRefSubtype"].as_str(), Some("s" | "d")) =>
        {
            &["TextMarkBlockRefID", "TextMarkBlockRefSubtype"]
        }
        "a" if n["TextMarkAHref"]
            .as_str()
            .is_some_and(|s| link(&siyuan::decode_entities(s)))
            && n.get("TextMarkATitle").is_none_or(Value::is_string) =>
        {
            &["TextMarkAHref", "TextMarkATitle"]
        }
        "tag" => &[],
        _ => return false,
    };
    n.as_object().is_some_and(|map| {
        map.keys().all(|k| {
            matches!(k.as_str(), "Type" | "TextMarkType" | "TextMarkTextContent")
                || allowed.contains(&k.as_str())
        })
    })
}

fn label(text: &str) -> Result<String> {
    if text.trim().is_empty() || text.len() > 4096 || text.chars().any(char::is_control) {
        return Err(LABEL);
    }
    Ok(siyuan::encode_mark(text))
}
impl Patch {
    pub(crate) fn apply(
        self,
        db: &Connection,
        from: i64,
        root: &mut Value,
        now: &str,
    ) -> Result<()> {
        let (&at, path) = self.parent.split_last().ok_or(BAD)?;
        let block = &paragraph::siblings(root, path, at, at)?[at];
        let nodes = block["Children"].as_array().map_or(&[][..], Vec::as_slice);
        let value = match self.value {
            Object::Formula { text } => {
                Some(json!({"Type":"NodeTextMark","TextMarkType":"inline-math",
                "TextMarkInlineMathContent":crate::math_edit::formula(&text,true)?}))
            }
            Object::Reference {
                target,
                subtype,
                text,
            } => {
                if !matches!(subtype.as_str(), "d" | "s") {
                    return Err(BAD);
                }
                check_target(db, from, root, block, &target)?;
                Some(
                    json!({"Type":"NodeTextMark","TextMarkType":"block-ref","TextMarkBlockRefSubtype":subtype,
                    "TextMarkBlockRefID":target,"TextMarkTextContent":label(&text)?}),
                )
            }
            Object::Tag { text } => {
                if !tags::valid(&text) {
                    return Err(Error::Invalid("标签名或层级无效"));
                }
                Some(
                    json!({"Type":"NodeTextMark","TextMarkType":"tag","TextMarkTextContent":siyuan::encode_mark(&text)}),
                )
            }
            Object::Link { href, title, text } => {
                if !link(&href) || title.len() > 4096 || title.chars().any(char::is_control) {
                    return Err(URL);
                }
                let mut n = json!({"Type":"NodeTextMark","TextMarkType":"a","TextMarkAHref":siyuan::encode_mark(&href),"TextMarkTextContent":label(&text)?});
                if !title.is_empty() {
                    n["TextMarkATitle"] = json!(siyuan::encode_mark(&title))
                }
                Some(n)
            }
            Object::Text { text }
                if self.old.is_some() && text.len() <= 65536 && !text.contains('\0') =>
            {
                Some(json!({"Type":"NodeText","Data":text}))
            }
            Object::Remove if self.old.is_some() => None,
            _ => return Err(BAD),
        };
        let tag = self.old.as_deref() == Some("tag")
            || value.as_ref().is_some_and(|v| v["TextMarkType"] == "tag");
        let before = tag.then(|| dates::labels(block)).transpose()?;
        let i = self.index;
        let (mut left, right) = if let Some(old) = self.old {
            if self.offset.is_some()
                || !nodes.get(i).is_some_and(|n| editable(n, &old))
                || nodes
                    .get(i + 1)
                    .is_some_and(|n| n["Type"] == "NodeKramdownSpanIAL")
                || value
                    .as_ref()
                    .is_some_and(|v| v["Type"] == "NodeTextMark" && v["TextMarkType"] != old)
            {
                return Err(BAD);
            }
            (nodes[..i].to_vec(), nodes[i + 1..].to_vec())
        } else if let Some(offset) = self.offset {
            format::split_leaf(nodes, i, offset)?
        } else {
            if i > nodes.len()
                || nodes.get(i).is_some_and(|n| {
                    matches!(
                        n["Type"].as_str(),
                        Some("NodeKramdownSpanIAL" | "NodeHeadingC8hMarker")
                    )
                })
            {
                return Err(BAD);
            }
            (nodes[..i].to_vec(), nodes[i..].to_vec())
        };
        // Lute merges adjacent marks on BlockDOM writeback, even a
        // dynamic and a static reference pointing to the same target.
        let separator = || json!({"Type":"NodeText", "Data":" "});
        let same_mark = |a: Option<&Value>, b: Option<&Value>| {
            let Some(style @ ("a" | "tag" | "block-ref" | "inline-math")) =
                a.and_then(|n| n["TextMarkType"].as_str())
            else {
                return false;
            };
            b.is_some_and(|n| n["TextMarkType"] == style)
        };
        if same_mark(left.last(), value.as_ref()) {
            left.push(separator());
        }
        left.extend(value);
        if same_mark(left.last(), right.first()) {
            left.push(separator());
        }
        left.extend(right);
        let block = paragraph::touch_path(root, &self.parent, now)?;
        block["Children"] = Value::Array(left);
        if let Some(before) = before {
            dates::refresh(block, before)?
        }
        Ok(())
    }
}
