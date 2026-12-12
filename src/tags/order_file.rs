//! SiYuan .siyuan/tag-sort.json. Paths are decoded and include virtual parents.
use super::{TagChange, valid};
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

pub(crate) type Groups = BTreeMap<String, Vec<String>>;
const LIMIT: usize = 16 * 1024 * 1024;
const LARGE: Error = Error::Invalid("标签排序文件超过 16 MiB");
const INVALID: Error = Error::Invalid("标签排序文件格式无效");

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Order<T> {
    version: u8,
    groups: T,
}

fn parent(label: &str) -> &str {
    label.rfind('/').map_or("", |i| &label[..=i])
}

fn siblings_in<'a>(group: &str, labels: &'a [String]) -> Result<HashSet<&'a str>> {
    let mut seen = HashSet::new();
    for label in labels {
        if !valid(label) || parent(label) != group || !seen.insert(label.as_str()) {
            return Err(Error::Invalid("标签排序包含重复、非法或不同级的标签"));
        }
    }
    Ok(seen)
}

fn validate(groups: &Groups) -> Result<()> {
    let mut remaining = LIMIT;
    for (group, labels) in groups {
        if !group.is_empty() && !group.strip_suffix('/').is_some_and(valid) {
            return Err(INVALID);
        }
        // Bound the raw strings before JSON escaping.
        remaining = remaining.checked_sub(group.len() + 5).ok_or(LARGE)?;
        for label in labels {
            remaining = remaining.checked_sub(label.len() + 3).ok_or(LARGE)?;
        }
        siblings_in(group, labels)?;
    }
    Ok(())
}

pub(crate) fn parse(bytes: &[u8]) -> Result<Groups> {
    if bytes.len() > LIMIT {
        return Err(LARGE);
    }
    let raw = std::str::from_utf8(bytes).map_err(|_| INVALID)?;
    // serde also accepts positional arrays for structs; the native file is an object.
    if !raw.trim_start().starts_with('{') {
        return Err(INVALID);
    }
    crate::unique_json::check(raw).map_err(|_| INVALID)?;
    let file: Order<Groups> = serde_json::from_str(raw).map_err(|_| INVALID)?;
    if file.version != 1 {
        return Err(Error::Invalid("不支持此标签排序文件版本"));
    }
    validate(&file.groups)?;
    Ok(file.groups)
}

pub(crate) fn encode(groups: &Groups) -> Result<Vec<u8>> {
    validate(groups)?;
    let raw = serde_json::to_string(&Order { version: 1, groups }).map_err(|_| INVALID)?;
    if raw.len() > LIMIT {
        return Err(LARGE);
    }
    // Match encoding/json.Marshal without allocating an unbounded expanded string.
    let mut out = String::with_capacity(raw.len());
    for c in raw.chars() {
        match c {
            '&' => out.push_str(r"\u0026"),
            '<' => out.push_str(r"\u003c"),
            '>' => out.push_str(r"\u003e"),
            '\u{2028}' => out.push_str(r"\u2028"),
            '\u{2029}' => out.push_str(r"\u2029"),
            _ => out.push(c),
        }
        if out.len() > LIMIT {
            return Err(LARGE);
        }
    }
    Ok(out.into_bytes())
}

pub(crate) fn move_tag(
    groups: &mut Groups,
    siblings: &[String],
    label: &str,
    target: &str,
    position: &str,
) -> Result<bool> {
    let group = parent(label);
    if label == target || parent(target) != group || !matches!(position, "before" | "after") {
        return Err(Error::Invalid("只能在不同的同级标签间调整顺序"));
    }
    let present = siblings_in(group, siblings)?;
    let saved = groups.get(group).map(Vec::as_slice).unwrap_or_default();
    let seen = siblings_in(group, saved)?;
    let mut visible: Vec<_> = saved
        .iter()
        .filter(|s| present.contains(s.as_str()))
        .collect();
    visible.extend(siblings.iter().filter(|s| !seen.contains(s.as_str())));
    let index = |name: &str| {
        visible
            .iter()
            .position(|s| *s == name)
            .ok_or(Error::Invalid("移动的标签或目标标签当前不可见"))
    };
    let from = index(label)?;
    let mut to = index(target)? + usize::from(position == "after");
    to -= usize::from(from < to);
    if from == to {
        return Ok(false);
    }
    let item = visible.remove(from);
    visible.insert(to, item);

    // Only fill visible slots. A closed notebook may own every other saved label.
    let mut visible = visible.into_iter();
    let mut next = Vec::new();
    let mut remaining = LIMIT;
    for original in saved
        .iter()
        .chain(siblings.iter().filter(|s| !seen.contains(s.as_str())))
    {
        let item = if present.contains(original.as_str()) {
            visible.next().ok_or(INVALID)?
        } else {
            original
        };
        remaining = remaining.checked_sub(item.len() + 3).ok_or(LARGE)?;
        next.push(item.clone());
    }
    let old = groups.insert(group.to_owned(), next);
    if let Err(err) = encode(groups) {
        if let Some(old) = old {
            groups.insert(group.to_owned(), old);
        } else {
            groups.remove(group);
        }
        return Err(err);
    }
    Ok(true)
}

fn remove(groups: &mut Groups, label: &str) -> bool {
    let group = parent(label);
    let Some(order) = groups.get_mut(group) else {
        return false;
    };
    let Some(i) = order.iter().position(|s| s == label) else {
        return false;
    };
    order.remove(i);
    if order.is_empty() {
        groups.remove(group);
    }
    true
}

fn rename(groups: &mut Groups, old: &str, new: &str) -> Result<bool> {
    let mut changed = false;
    if parent(old) == parent(new)
        && let Some(order) = groups.get_mut(parent(old))
        && !order.iter().any(|s| s == new)
        && let Some(slot) = order.iter_mut().find(|s| *s == old)
    {
        *slot = new.to_owned();
        changed = true;
    } else if remove(groups, old) {
        changed = true;
    }

    // Detach the entire subtree before merging. Old and new paths can overlap.
    let prefix = format!("{old}/");
    let mut moved = Groups::new();
    let mut remaining = LIMIT;
    let mut replace = |path: &str| -> Result<String> {
        let suffix = path.strip_prefix(old).ok_or(INVALID)?;
        remaining = remaining
            .checked_sub(new.len() + suffix.len())
            .ok_or(LARGE)?;
        Ok(format!("{new}{suffix}"))
    };
    for (group, labels) in groups
        .range(prefix.clone()..)
        .take_while(|(g, _)| g.starts_with(&prefix))
    {
        let dest = replace(group)?;
        let mut items = Vec::new();
        for label in labels {
            let item = replace(label)?;
            if !valid(&item) {
                return Err(Error::Invalid("重命名后排序中的子标签无效或超过 1024 字节"));
            }
            items.push(item);
        }
        moved.insert(dest, items);
    }
    if !moved.is_empty() {
        changed = true;
        groups.retain(|g, _| !g.starts_with(&prefix));
        for (dest, mut items) in moved {
            let order = groups.entry(dest).or_default();
            let seen: HashSet<_> = order.iter().collect();
            items.retain(|s| !seen.contains(s));
            order.append(&mut items);
        }
    }
    Ok(changed)
}

pub(crate) fn change(groups: &mut Groups, change: &TagChange) -> Result<bool> {
    change.validate()?;
    let mut next = groups.clone();
    let changed = match change {
        TagChange::Rename { old, new } => rename(&mut next, old, new)?,
        TagChange::Remove { labels } => {
            let mut changed = false;
            let selected: HashSet<_> = labels.iter().collect();
            next.retain(|_, order| {
                let count = order.len();
                order.retain(|label| !selected.contains(label));
                changed |= order.len() != count;
                count == 0 || !order.is_empty()
            });
            changed
        }
    };
    if changed {
        encode(&next)?;
        *groups = next;
    }
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    fn renamed(groups: &mut Groups, old: &str, new: &str) -> Result<bool> {
        change(
            groups,
            &TagChange::Rename {
                old: old.into(),
                new: new.into(),
            },
        )
    }

    #[test]
    fn native_file_and_damaged_input() {
        let raw = r#"{"version":1,"groups":{"":["x","A\u0026B"],"x/":["x/汉字","x/\u003c\u003e\u2028a\u2029b"]}}"#;
        let groups = parse(raw.as_bytes()).unwrap();
        assert_eq!(groups[""], ["x", "A&B"]);
        assert_eq!(encode(&groups).unwrap(), raw.as_bytes());
        for bad in [
            r#"[1,{}]"#,
            r#"{"version":2,"groups":{}}"#,
            r#"{"version":1,"groups":null}"#,
            r#"{"version":1,"groups":{},"extra":true}"#,
            r#"{"version":1,"version":1,"groups":{}}"#,
            r#"{"version":1,"groups":{"x/":[],"\u0078/":[]}}"#,
            r#"{"version":1,"groups":{"x":[]}}"#,
            r#"{"version":1,"groups":{"x/":["y/a"]}}"#,
            r#"{"version":1,"groups":{"x/":["x/a","x/a"]}}"#,
            r#"{"version":1,"groups":{"":[""]}}"#,
        ] {
            assert!(parse(bad.as_bytes()).is_err(), "{bad}");
        }
        let mut bytes = raw.as_bytes().to_owned();
        bytes.resize(LIMIT, b' ');
        assert_eq!(parse(&bytes).unwrap(), groups);
        bytes.push(b' ');
        assert!(parse(&bytes).is_err());
    }

    #[test]
    fn visible_moves_leave_hidden_slots_and_noops_intact() {
        let mut groups = Groups::from([("p/".into(), labels(&["p/10", "p/offline", "p/1"]))]);
        let siblings = labels(&["p/1", "p/2", "p/10"]);
        assert!(move_tag(&mut groups, &siblings, "p/2", "p/1", "before").unwrap());
        assert_eq!(groups["p/"], ["p/10", "p/offline", "p/2", "p/1"]);
        assert!(!move_tag(&mut groups, &siblings, "p/2", "p/10", "after").unwrap());
        assert!(move_tag(&mut groups, &siblings, "p/10", "p/1", "after").unwrap());
        assert_eq!(groups["p/"], ["p/2", "p/offline", "p/1", "p/10"]);
        let root = labels(&["archive", "p"]);
        assert!(!move_tag(&mut groups, &root, "archive", "p", "before").unwrap());
        assert!(!groups.contains_key(""));
        assert!(move_tag(&mut groups, &root, "p", "archive", "before").unwrap());
        assert_eq!(groups[""], ["p", "archive"]);
        let before = groups.clone();
        for (label, target, pos) in [
            ("p/1", "p/offline", "before"),
            ("p/1", "p", "before"),
            ("p/1", "p/1", "after"),
            ("p/1", "p/2", "inside"),
        ] {
            assert!(move_tag(&mut groups, &siblings, label, target, pos).is_err());
        }
        assert!(
            move_tag(
                &mut groups,
                &labels(&["p", "p", "archive"]),
                "archive",
                "p",
                "after"
            )
            .is_err()
        );
        assert_eq!(groups, before);
    }

    #[test]
    fn rename_merges_destination_first_and_remove_is_exact() {
        let mut groups = parse(br#"{"version":1,"groups":{"":["archive","p","work"],"p/":["p/2","p/1"],"p/1/":["p/1/deep"],"p/2/":["p/2/deep"],"work/":["work/1","work/3"],"work/1/":["work/1/first"],"p-old/":["p-old/1"]}}"#).unwrap();
        assert!(renamed(&mut groups, "p", "work").unwrap());
        assert_eq!(groups[""], ["archive", "work"]);
        assert_eq!(groups["work/"], ["work/1", "work/3", "work/2"]);
        assert_eq!(groups["work/1/"], ["work/1/first", "work/1/deep"]);
        assert_eq!(groups["p-old/"], ["p-old/1"]);
        assert!(renamed(&mut groups, "work/2", "work/4").unwrap());
        assert_eq!(groups["work/"], ["work/1", "work/3", "work/4"]);
        assert!(renamed(&mut groups, "work/4", "archive/4").unwrap());
        assert_eq!(groups["archive/4/"], ["archive/4/deep"]);
        assert!(!groups.contains_key("archive/"));
        let remove = TagChange::Remove {
            labels: labels(&["work/1", "p-old/1"]),
        };
        assert!(change(&mut groups, &remove).unwrap());
        assert!(!change(&mut groups, &remove).unwrap());
        assert_eq!(groups["work/"], ["work/3"]);
        assert_eq!(groups["work/1/"], ["work/1/first", "work/1/deep"]);
        assert!(!groups.contains_key("p-old/"));
    }

    #[test]
    fn overlapping_prefixes_move_only_once() {
        let mut groups =
            parse(br#"{"version":1,"groups":{"":["x"],"x/":["x/a"],"x/a/":["x/a/b"]}}"#).unwrap();
        assert!(renamed(&mut groups, "x", "x/a").unwrap());
        assert_eq!(groups.len(), 2);
        assert_eq!(groups["x/a/"], ["x/a/a"]);
        assert_eq!(groups["x/a/a/"], ["x/a/a/b"]);
    }

    #[test]
    fn prefix_expansion_is_bounded_and_atomic() {
        let mut groups =
            Groups::from([("x/".into(), (0..17000).map(|i| format!("x/{i}")).collect())]);
        let original = groups.clone();
        for prefix in ["汉".repeat(341), "a".repeat(1000), "&".repeat(180)] {
            assert!(renamed(&mut groups, "x", &prefix).is_err());
            assert_eq!(groups, original);
        }
    }
}
