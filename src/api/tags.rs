//! Read-only /api/tag/getTag. Do not persist a caller's sorting preference.
use crate::{Error, Result};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet},
};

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
    let mut out = String::with_capacity(name.len());
    for c in name.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&#34;"),
            '\'' => out.push_str("&#39;"),
            '\r' => out.push_str("&#13;"),
            _ => out.push(c),
        }
    }
    out
}

fn key(escaped: &str, mode: i64) -> Vec<u8> {
    // SiYuan ignores emoji, invisible characters and private-use characters.
    if matches!(mode, 7 | 8) {
        return Vec::new();
    }
    let mut text = escaped.replace('\u{a0}', " ");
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

fn compare_labels(a: &[u8], b: &[u8], left: &str, right: &str) -> Ordering {
    natural(a, b).then_with(|| left.cmp(right))
}

// Compare the final (unescaped) segment, not the complete tag path.
// Keep the escaped bytes as a deterministic tie breaker for equal
// numeric chunks and for labels differing only by ignored characters.
pub(crate) fn natural_labels(left: &str, right: &str) -> Ordering {
    let simple = |s: &str| {
        s.bytes()
            .all(|b| matches!(b, b' '..=b'~') && !matches!(b, b'&' | b'<' | b'>' | b'"' | b'\''))
    };
    if simple(left) && simple(right) {
        return compare_labels(left.as_bytes(), right.as_bytes(), left, right);
    }
    let (a, b) = (escape(left), escape(right));
    compare_labels(&key(&a, 6), &key(&b, 6), &a, &b)
}

#[derive(Default)]
struct Tag {
    count: usize,
    created: i64,
    children: BTreeMap<String, Self>,
}

struct Tree {
    mode: i64,
    limit: bool,
    groups: crate::tags::order_file::Groups,
    total: usize,
    bytes: usize,
}

impl Tree {
    fn render(
        &mut self,
        mut tags: BTreeMap<String, Tag>,
        path: &mut String,
        prefix: &str,
        depth: usize,
    ) -> Result<Value> {
        // Both configuration keys and entries are unescaped. Consume each
        // group once, ignoring stale labels without ranking unrelated tags.
        let mut ordered = Vec::new();
        if let Some(labels) = self.groups.remove(path.as_str()) {
            for label in labels {
                if let Some(local) = label.strip_prefix(path.as_str())
                    && let Some((name, tag)) = tags.remove_entry(local)
                {
                    ordered.push((name, tag));
                }
            }
        }
        // Cache comparison keys for the unranked siblings only.
        let mut rest = tags
            .into_iter()
            .map(|(name, node)| {
                let escaped = escape(&name);
                (key(&escaped, self.mode), escaped, name, node)
            })
            .collect::<Vec<_>>();
        rest.sort_by(|(a, ea, _, left), (b, eb, _, right)| match self.mode {
            0 => a.cmp(b),
            1 => b.cmp(a),
            5 => natural(b, a),
            6 => compare_labels(a, b, ea, eb),
            7 => left.count.cmp(&right.count),
            8 => right.count.cmp(&left.count),
            16 => right.created.cmp(&left.created).then_with(|| natural(a, b)),
            _ => natural(a, b),
        });
        let ranked = ordered
            .into_iter()
            .map(|(name, tag)| (escape(&name), name, tag));
        let remaining = rest
            .into_iter()
            .map(|(_, escaped, name, tag)| (escaped, name, tag));
        let mut result = Vec::new();
        for (escaped, name, tag) in ranked.chain(remaining) {
            self.total += 1;
            let mut label = prefix.to_owned();
            if depth > 0 {
                label.push('/');
            }
            label.push_str(&escaped);
            self.bytes += label.len() + name.len() + 96;
            if self.bytes > MAX_BYTES {
                return Err(Error::Invalid("返回内容过大"));
            }
            let mut item = json!({
                "name":name,"label":label,"depth":depth,
                "type":"tag","count":tag.count,"children":null
            });
            if !tag.children.is_empty() {
                let start = path.len();
                path.push_str(&name);
                path.push('/');
                item["children"] = self.render(tag.children, path, &label, depth + 1)?;
                path.truncate(start);
            }
            result.push(item);
            // The native UI returns the entire first subtree crossing the limit.
            if depth == 0 && self.limit && self.total > MAX_LIST {
                break;
            }
        }
        Ok(Value::Array(result))
    }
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
    let mut scopes = BTreeSet::new();
    crate::tags::documents(db, None, |_, _, scope, root| {
        let mut dates = Dates::new();
        if mode == 16 {
            collect_dates(root, &mut dates);
        }
        crate::tags::collect(root, "", &mut |block, label| {
            if mode == 6 && scopes.len() < 2 {
                scopes.insert(scope);
            }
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
    let groups = if mode == 6 {
        crate::tags::order::api_groups(db, &scopes)?
    } else {
        BTreeMap::new()
    };
    Tree {
        mode,
        limit,
        groups,
        total: 0,
        bytes: 0,
    }
    .render(tags, &mut String::new(), "", 0)
}

#[cfg(test)]
mod tests {
    use super::natural_labels;
    use std::cmp::Ordering;

    #[test]
    fn reorder_and_read_compare_raw_segments_with_escaped_ties() {
        for (left, right) in [
            ("Day2", "Day10"),
            ("Day02", "Day2"),
            ("<demo>", "2"),
            ("a", "🌱a"),
            ("AT&T", "AT&amp;T"),
        ] {
            assert_eq!(natural_labels(left, right), Ordering::Less);
            assert_eq!(natural_labels(right, left), Ordering::Greater);
            assert_eq!(natural_labels(left, left), Ordering::Equal);
        }
    }
}
