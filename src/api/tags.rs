//! Read-only /api/tag/getTag. Do not persist a caller's sorting preference.
use crate::{Error, Result};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::{cmp::Ordering, collections::BTreeMap};

const MAX_LIST: usize = 512;
const MAX_BYTES: usize = 32 * 1024 * 1024;

// Only sort 16 needs the per-block creation dates. Ignore missing and
// malformed attributes, as the native index does.
type Dates = BTreeMap<String, BTreeMap<String, i64>>;
fn collect_dates(node: &Value, dates: &mut Dates) {
    if let (Some(id), Some(raw)) = (
        node["ID"].as_str(),
        node["Properties"]["custom-sy-tag-created"].as_str(),
    ) && let Ok(values) =
        serde_json::from_str(raw).or_else(|_| serde_json::from_str(&crate::attributes::decode(raw)))
    {
        dates.insert(id.to_owned(), values);
    }
    if let Some(children) = node["Children"].as_array() {
        for child in children {
            collect_dates(child, dates);
        }
    }
}

// Lute's html.EscapeString uses numeric quote entities. Only the path
// label remains escaped on the wire; name is plain text.
fn escape(name: &str) -> String {
    name.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&#34;")
        .replace('\'', "&#39;")
        .replace('\r', "&#13;")
}

fn key(name: &str, mode: i64) -> Vec<u8> {
    // SiYuan ignores emoji, invisible characters and private-use characters.
    if matches!(mode, 7 | 8) {
        return Vec::new();
    }
    let mut text = escape(name).replace('\u{a0}', " ");
    text.retain(|c| {
        !c.is_control()
            && !matches!(c as u32,
        0xa9 | 0xae | 0x200b..=0x200f | 0x203c | 0x2047..=0x2049 | 0x2139 | 0x2122 |
        0x2190..=0x21ff | 0x2300..=0x23ff | 0x2460..=0x24ff | 0x25a0..=0x27bf |
        0x2900..=0x297f | 0x2b00..=0x2bf0 | 0x3030 | 0x303d | 0x3297 | 0x3299 |
        0xe000..=0xf8ff | 0xfe00..=0xfeff | 0x10000..=0x10ffff)
    });
    // Despite its name, util.UTF82GBK uses simplifiedchinese.All[0]
    // (GB18030). The natural sorter compares the original UTF-8 chunks.
    if matches!(mode, 0 | 1) {
        encoding_rs::GB18030
            .encode(&text.to_lowercase())
            .0
            .into_owned()
    } else {
        text.into_bytes()
    }
}

fn chunks(text: &[u8]) -> impl Iterator<Item = &[u8]> {
    text.chunk_by(|a, b| a.is_ascii_digit() == b.is_ascii_digit())
}

// Compare decimal chunks without parsing them into a bounded integer.
// This keeps the ordering transitive even for tags containing huge numbers.
fn decimal(chunk: &[u8]) -> &[u8] {
    let first = chunk.iter().position(|&n| n != b'0').unwrap_or(chunk.len());
    &chunk[first..]
}

fn natural(left: &[u8], right: &[u8]) -> Ordering {
    let mut right = chunks(right);
    for a in chunks(left) {
        let Some(b) = right.next() else {
            return Ordering::Greater;
        };
        let order = if a[0].is_ascii_digit() && b[0].is_ascii_digit() {
            let (x, y) = (decimal(a), decimal(b));
            x.len().cmp(&y.len()).then_with(|| x.cmp(y))
        } else {
            a.cmp(b)
        };
        if !order.is_eq() {
            return order;
        }
    }
    if right.next().is_some() {
        Ordering::Less
    } else {
        Ordering::Equal
    }
}

#[derive(Default)]
struct Tag {
    count: usize,
    created: i64,
    children: BTreeMap<String, Self>,
}

fn render(
    tags: BTreeMap<String, Tag>,
    prefix: &str,
    depth: usize,
    mode: i64,
    limit: bool,
    total: &mut usize,
    bytes: &mut usize,
) -> Result<Value> {
    let mut group = tags
        .into_iter()
        .map(|(name, node)| (key(&name, mode), name, node))
        .collect::<Vec<_>>();
    group.sort_by(|(a, _, left), (b, _, right)| match mode {
        0 => a.cmp(b),
        1 => b.cmp(a),
        5 => natural(b, a),
        7 => left.count.cmp(&right.count),
        8 => right.count.cmp(&left.count),
        16 => right.created.cmp(&left.created).then_with(|| natural(a, b)),
        // Custom groups live in the global .siyuan/tag-sort.json, which
        // isn't imported. Use the native fallback for unranked siblings.
        _ => natural(a, b),
    });
    let mut result = Vec::new();
    for (_, name, tag) in group {
        *total += 1;
        let mut label = prefix.to_owned();
        if depth > 0 {
            label.push('/');
        }
        label.push_str(&escape(&name));
        *bytes += label.len() + name.len() + 96;
        if *bytes > MAX_BYTES {
            return Err(Error::Invalid("返回内容过大"));
        }
        let mut item = json!({
            "name":name,"label":label,"depth":depth,
            "type":"tag","count":tag.count,"children":null
        });
        if !tag.children.is_empty() {
            item["children"] = render(tag.children, &label, depth + 1, mode, limit, total, bytes)?;
        }
        result.push(item);
        // The native UI returns the entire first subtree crossing the limit.
        if depth == 0 && limit && *total > MAX_LIST {
            break;
        }
    }
    Ok(Value::Array(result))
}

fn invalid(field: &str, value: &Value, expected: &str) -> Error {
    let kind = match value {
        Value::Bool(_) => "bool",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
        Value::Null => "null",
    };
    Error::Api {
        code: -1,
        msg: format!(
            "Field [{field}] has an invalid type: json: cannot unmarshal {kind} into Go value of type {expected}"
        ),
        data: Value::Null,
    }
}

pub(super) fn get(db: &Connection, body: &Value) -> Result<Value> {
    if !body["ignoreMaxListHint"].is_null() && !body["ignoreMaxListHint"].is_boolean() {
        return Err(invalid(
            "ignoreMaxListHint",
            &body["ignoreMaxListHint"],
            "bool",
        ));
    }
    if !body["app"].is_null() && !body["app"].is_string() {
        return Err(invalid("app", &body["app"], "string"));
    }
    if !body["sort"].is_null() && !body["sort"].is_number() {
        return Err(invalid("sort", &body["sort"], "float64"));
    }
    let mode = body["sort"].as_f64().unwrap_or_default() as i64;
    let limit = body["ignoreMaxListHint"] != true;
    let mut tags = BTreeMap::new();
    let mut remaining = MAX_BYTES;
    crate::tags::documents(db, None, |_, _, root| {
        let mut dates = Dates::new();
        if mode == 16 {
            collect_dates(root, &mut dates);
        }
        crate::tags::collect(root, "", &mut |block, label| {
            let created = dates
                .get(block)
                .and_then(|d| d.get(&label))
                .copied()
                .unwrap_or_default();
            let mut group = &mut tags;
            let mut parts = label.split('/').enumerate().peekable();
            while let Some((depth, name)) = parts.next() {
                if depth >= 60 {
                    return Err(Error::Invalid("标签层级过深"));
                }
                if !group.contains_key(name) {
                    remaining = remaining
                        .checked_sub(name.len() + 96)
                        .ok_or(Error::Invalid("标签树过大"))?;
                }
                let tag = group.entry(name.to_owned()).or_insert_with(Tag::default);
                tag.created = tag.created.max(created);
                if parts.peek().is_none() {
                    tag.count += 1;
                }
                group = &mut tag.children;
            }
            Ok(())
        })
    })?;
    render(tags, "", 0, mode, limit, &mut 0, &mut 0)
}
