//! Native list/quote commands. Only the wrapper hierarchy changes here.
//! Splitting inline runs is delegated to the ordinary paragraph command.
use crate::{Error, Result, block_dom, blocks, paragraph};
use base64::{Engine, engine::general_purpose::STANDARD};
use rusqlite::Connection;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashSet;

#[derive(Debug, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    Indent,
    Outdent,
    Next,
    ExitQuote,
    Wrap { style: Style },
    Taskify { checked: bool },
}
#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Style {
    Bullet,
    Number,
    Task,
    Done,
    Quote,
}

const BAD: Error =
    Error::Invalid("请选择普通列表项或引述中的段落，混合类型、复杂标记及折叠内容暂不支持");
const LOSS: Error = Error::Invalid("将移除的外层块含独立属性或特殊标记，已保留原结构");
const TAIL: Error = Error::Invalid("仅支持从末尾退出，请先将光标放到最后一项");
const FIRST: Error = Error::Invalid("首项没有可缩进到的上一项");
fn nodes(n: &Value) -> Result<&Vec<Value>> {
    n["Children"].as_array().ok_or(BAD)
}
fn kids(n: &mut Value) -> Result<&mut Vec<Value>> {
    n["Children"].as_array_mut().ok_or(BAD)
}
fn part(path: &[usize]) -> Result<(usize, &[usize])> {
    path.split_last().map(|(&i, p)| (i, p)).ok_or(BAD)
}
fn id(n: &Value) -> Result<&str> {
    let id = n["ID"]
        .as_str()
        .filter(|s| crate::api::valid(s))
        .ok_or(BAD)?;
    if n["Properties"].get("id").is_some_and(|v| v != id) || n["Properties"]["fold"] == "1" {
        return Err(BAD);
    }
    Ok(id)
}
fn free_after(owner: &Value, at: usize) -> Result<()> {
    if nodes(owner)?.get(at + 1).is_some_and(|n| {
        matches!(
            n["Type"].as_str(),
            Some("NodeKramdownBlockIAL" | "NodeKramdownSpanIAL")
        )
    }) {
        return Err(LOSS);
    }
    Ok(())
}
fn typ(n: &Value) -> Result<u64> {
    let Some(data) = n["ListData"].as_object() else {
        return Err(BAD);
    };
    match data.get("Typ").map_or(Some(0), Value::as_u64) {
        Some(t @ (0 | 1 | 3)) => Ok(t),
        _ => Err(BAD),
    }
}
fn start(list: &Value) -> Result<u64> {
    let first = nodes(list)?.first().ok_or(BAD)?;
    Ok(first["ListData"]["Num"]
        .as_u64()
        .or_else(|| list["ListData"]["Start"].as_u64())
        .unwrap_or(1))
}
fn validate(list: &Value) -> Result<u64> {
    if list["Type"] != "NodeList" {
        return Err(BAD);
    }
    id(list)?;
    let t = typ(list)?;
    if nodes(list)?.is_empty() {
        return Err(BAD);
    }
    for child in nodes(list)? {
        if child["Type"] != "NodeListItem" || typ(child)? != t || nodes(child)?.is_empty() {
            return Err(BAD);
        }
        let marker = child["Children"][0]["Type"] == "NodeTaskListItemMarker";
        if marker != (t == 3)
            || t == 1 && child["ListData"].get("Delimiter").is_some_and(|v| v != 46)
        {
            return Err(BAD);
        }
    }
    Ok(t)
}
fn renumber(list: &mut Value, first: u64, now: &str) -> Result<()> {
    if typ(list)? == 1 {
        let marker = |n| STANDARD.encode(format!("{n}."));
        if first > 999_999_999 || nodes(list)?.len() as u64 > 1_000_000_000 - first {
            return Err(BAD);
        }
        for (i, item) in kids(list)?.iter_mut().enumerate() {
            let number = first + i as u64;
            if item["ListData"]["Num"] != number || item["ListData"]["Marker"] != marker(number) {
                id(item)?;
                item["ListData"]["Num"] = json!(number);
                item["ListData"]["Marker"] = json!(marker(number));
                item["ListData"]["Delimiter"] = json!(46);
                if let Some(data) = item["Data"].as_str().filter(|s| !s.is_empty()) {
                    if data
                        .strip_suffix('.')
                        .and_then(|v| v.parse::<u64>().ok())
                        .is_none()
                    {
                        return Err(BAD);
                    }
                    item["Data"] = json!(format!("{number}."));
                }
                blocks::touch(item, now)?;
            }
            if item["ListData"].get("Start").is_some_and(|n| n != first) {
                id(item)?;
                item["ListData"]["Start"] = json!(first);
                blocks::touch(item, now)?;
            }
        }
        for (key, val) in [
            ("Num", json!(first)),
            ("Start", json!(first)),
            ("Marker", json!(marker(first))),
        ] {
            if list["ListData"].get(key).is_some() {
                list["ListData"][key] = val
            }
        }
    }
    blocks::touch(list, now)
}
fn release(n: &Value, removed: &mut Vec<String>) -> Result<()> {
    let data = n["Data"].as_str().unwrap_or("");
    let allowed = matches!(data, "" | "*" | "-" | "+")
        || data
            .strip_suffix('.')
            .and_then(|s| s.parse::<u64>().ok())
            .is_some();
    if !allowed
        || n.get("Data").is_some_and(|v| !v.is_string())
        || n.as_object().ok_or(BAD)?.keys().any(|k| {
            !matches!(
                k.as_str(),
                "Type" | "ID" | "Children" | "Properties" | "ListData" | "Data"
            )
        })
        || n["Properties"]
            .as_object()
            .is_some_and(|map| map.keys().any(|k| !matches!(k.as_str(), "id" | "updated")))
        || n["ListData"].as_object().is_some_and(|map| {
            map.keys().any(|k| {
                !matches!(
                    k.as_str(),
                    "Typ"
                        | "Tight"
                        | "BulletChar"
                        | "Padding"
                        | "Checked"
                        | "Marker"
                        | "Num"
                        | "Start"
                        | "Delimiter"
                )
            })
        })
    {
        return Err(LOSS);
    }
    removed.push(id(n)?.to_owned());
    Ok(())
}
fn disposable_marker(n: &Value) -> Result<()> {
    if n.as_object().ok_or(BAD)?.keys().any(|k| {
        !matches!(
            k.as_str(),
            "Type" | "Data" | "TaskListItemChecked" | "TaskListItemMarker"
        )
    }) || n
        .get("TaskListItemChecked")
        .is_some_and(|v| !v.is_boolean())
        || n.get("Data")
            .is_some_and(|d| !matches!(d.as_str(), Some("" | ">" | "[ ]" | "[x]" | "[X]")))
        || n.get("TaskListItemMarker")
            .is_some_and(|v| !matches!(v.as_u64(), Some(0 | 32 | 88 | 120)))
    {
        return Err(LOSS);
    }
    Ok(())
}
fn marker(checked: bool) -> Value {
    json!({"Type":"NodeTaskListItemMarker","TaskListItemMarker":if checked{88}else{32},"TaskListItemChecked":checked})
}
struct Context<'a> {
    db: &'a Connection,
    now: &'a str,
    created: Vec<String>,
}
impl Context<'_> {
    fn wrapper(&mut self, kind: &str, children: Vec<Value>) -> Result<Value> {
        let key = blocks::new_id(self.db, self.now)?;
        let mut n =
            json!({"Type":kind,"ID":key,"Properties":{"id":key,"updated":self.now},"Children":[]});
        block_dom::write::fresh(self.db, std::slice::from_mut(&mut n), self.now)?;
        self.created.push(key);
        n["Children"] = Value::Array(children);
        Ok(n)
    }
    fn item(&mut self, t: u64, checked: bool, mut children: Vec<Value>) -> Result<Value> {
        if t == 3 {
            children.insert(0, marker(checked))
        }
        let mut item = self.wrapper("NodeListItem", children)?;
        item["ListData"] = match t {
            0 => json!({"BulletChar":42,"Marker":"Kg=="}),
            1 => json!({"Typ":1,"Delimiter":46,"Num":1,"Marker":"MS4="}),
            3 => json!({"Typ":3,"BulletChar":42,"Marker":"Kg==","Checked":checked}),
            _ => return Err(BAD),
        };
        Ok(item)
    }
    fn list(&mut self, t: u64, items: Vec<Value>) -> Result<Value> {
        let mut list = self.wrapper("NodeList", items)?;
        list["ListData"] = if t == 0 { json!({}) } else { json!({"Typ":t}) };
        renumber(&mut list, 1, self.now)?;
        Ok(list)
    }
    fn nest(&mut self, parent: &mut Value, t: u64, items: Vec<Value>) -> Result<()> {
        id(parent)?;
        blocks::touch(parent, self.now)?;
        let children = kids(parent)?;
        let tail = children.last_mut().ok_or(BAD)?;
        if tail["Type"] == "NodeList" {
            if validate(tail)? != t {
                return Err(BAD);
            }
            let first = start(tail)?;
            kids(tail)?.extend(items);
            renumber(tail, first, self.now)
        } else if blocks::is_block(tail) && tail["Type"] != "NodeDocument" {
            children.push(self.list(t, items)?);
            Ok(())
        } else {
            Err(BAD)
        }
    }
    fn run(
        &mut self,
        root: &mut Value,
        path: &[usize],
        action: Action,
        removed: &mut Vec<String>,
    ) -> Result<()> {
        let (p, parent) = part(path)?;
        let old = &paragraph::siblings(root, parent, p, p)?[p];
        if old["Type"] != "NodeParagraph" {
            return Err(BAD);
        }
        id(old)?;
        if let Action::Wrap { style } = action {
            let scope = paragraph::touch_path(root, parent, self.now)?;
            if scope["Type"] == "NodeListItem" {
                return Err(BAD);
            }
            let children = kids(scope)?;
            let mut line = children.remove(p);
            blocks::touch(&mut line, self.now)?;
            let node = match style {
                Style::Quote => self.wrapper(
                    "NodeBlockquote",
                    vec![json!({"Type":"NodeBlockquoteMarker","Data":">"}), line],
                )?,
                other => {
                    let t = match other {
                        Style::Bullet => 0,
                        Style::Number => 1,
                        _ => 3,
                    };
                    let item = self.item(t, matches!(style, Style::Done), vec![line])?;
                    self.list(t, vec![item])?
                }
            };
            children.insert(p, node);
            return Ok(());
        }
        let (i, container) = part(parent)?;
        if matches!(action, Action::ExitQuote) {
            let owner = paragraph::touch_path(root, container, self.now)?;
            free_after(owner, i)?;
            let quote = &mut kids(owner)?[i];
            if quote["Type"] != "NodeBlockquote"
                || quote["Children"][0]["Type"] != "NodeBlockquoteMarker"
            {
                return Err(BAD);
            }
            let mut line = kids(quote)?.remove(p);
            blocks::touch(&mut line, self.now)?;
            if nodes(quote)?.len() == 1 {
                disposable_marker(&quote["Children"][0])?;
                release(quote, removed)?;
                kids(owner)?[i] = line;
            } else {
                blocks::touch(quote, self.now)?;
                if p > 1 && p < nodes(quote)?.len() {
                    let mut right = kids(quote)?.split_off(p);
                    right.insert(0, json!({"Type":"NodeBlockquoteMarker","Data":">"}));
                    let tail = self.wrapper("NodeBlockquote", right)?;
                    kids(owner)?.insert(i + 1, tail);
                }
                kids(owner)?.insert(i + usize::from(p > 1), line);
            }
            return Ok(());
        }
        let (j, scope) = part(container)?;
        let owner = paragraph::touch_path(root, scope, self.now)?;
        free_after(owner, j)?;
        let nested = owner["Type"] == "NodeListItem";
        let list = &mut kids(owner)?[j];
        let t = validate(list)?;
        let first = start(list)?;
        let item = &mut kids(list)?[i];
        blocks::touch(item, self.now)?;
        match action {
            Action::Indent => {
                let prev = i.checked_sub(1).ok_or(FIRST)?;
                let moved = kids(list)?.remove(i);
                self.nest(&mut kids(list)?[prev], t, vec![moved])?;
            }
            Action::Next => {
                if p <= usize::from(t == 3) {
                    return Err(BAD);
                }
                let tail = kids(item)?.split_off(p);
                let next = self.item(t, false, tail)?;
                kids(list)?.insert(i + 1, next);
            }
            Action::Taskify { checked } => {
                if t != 0
                    || item["ListData"].get("Checked").is_some()
                    || nodes(list)?.len() != 1
                    || p != 0
                {
                    return Err(BAD);
                }
                let item = &mut kids(list)?[i];
                item["ListData"]["Typ"] = json!(3);
                item["ListData"]["Checked"] = json!(checked);
                kids(item)?.insert(0, marker(checked));
                list["ListData"]["Typ"] = json!(3);
            }
            Action::Outdent if nested => {
                if j + 1 != nodes(owner)?.len() {
                    return Err(TAIL);
                }
                let list = &mut kids(owner)?[j];
                let tail = kids(list)?.split_off(i + 1);
                let mut moved = kids(list)?.pop().ok_or(BAD)?;
                // A first item can take the remaining sublist with it. Keep
                // the wrapper ID, its attributes and incoming references.
                if i == 0
                    && !tail.is_empty()
                    && nodes(&moved)?
                        .last()
                        .is_some_and(|n| n["Type"] != "NodeList")
                {
                    let mut sub = kids(owner)?.pop().ok_or(BAD)?;
                    sub["Children"] = Value::Array(tail);
                    renumber(&mut sub, first, self.now)?;
                    kids(&mut moved)?.push(sub);
                } else {
                    if !tail.is_empty() {
                        self.nest(&mut moved, t, tail)?
                    }
                    if i == 0 {
                        release(list, removed)?;
                        kids(owner)?.pop();
                    } else {
                        renumber(list, first, self.now)?
                    }
                }
                let (k, outer) = part(scope)?;
                let outer = paragraph::touch_path(root, outer, self.now)?;
                if validate(outer)? != t {
                    return Err(BAD);
                }
                let first = start(outer)?;
                kids(outer)?.insert(k + 1, moved);
                return renumber(outer, first, self.now);
            }
            Action::Outdent => {
                if p != usize::from(t == 3) || p + 1 != nodes(item)?.len() {
                    return Err(BAD);
                }
                if t == 3 {
                    disposable_marker(&item["Children"][0])?;
                }
                release(item, removed)?;
                let mut line = kids(item)?.pop().ok_or(BAD)?;
                blocks::touch(&mut line, self.now)?;
                kids(list)?.remove(i);
                if nodes(list)?.is_empty() {
                    release(list, removed)?;
                    kids(owner)?[j] = line;
                } else {
                    // SiYuan's breakList restarts the right ordered list at 1.
                    let right = if i > 0 && i < nodes(list)?.len() {
                        Some(self.list(t, kids(list)?.split_off(i))?)
                    } else {
                        None
                    };
                    renumber(list, first, self.now)?;
                    if let Some(tail) = right {
                        kids(owner)?.insert(j + 1, tail);
                    }
                    kids(owner)?.insert(j + usize::from(i > 0), line);
                }
                return Ok(());
            }
            _ => return Err(BAD),
        }
        renumber(list, first, self.now)
    }
}

pub(crate) fn apply(
    db: &Connection,
    root: &mut Value,
    path: &[usize],
    action: Action,
    now: &str,
    removed: &mut Vec<String>,
) -> Result<()> {
    let mut ctx = Context {
        db,
        now,
        created: vec![],
    };
    let old = removed.len();
    ctx.run(root, path, action, removed)?;
    // Moving a subtree changes the depth of all its descendants. The
    // client can predict only editable rows, so verify the full block tree.
    let mut stack = vec![(&*root, 0usize)];
    let mut seen = HashSet::new();
    while let Some((node, depth)) = stack.pop() {
        if depth > 63
            || node["ID"]
                .as_str()
                .is_some_and(|id| !id.is_empty() && !seen.insert(id))
        {
            return Err(BAD);
        }
        if let Some(children) = node["Children"].as_array() {
            stack.extend(
                children
                    .iter()
                    .filter(|child| blocks::is_block(child))
                    .map(|child| (child, depth + 1)),
            );
        }
    }
    let ids = ctx
        .created
        .iter()
        .map(String::as_str)
        .collect::<HashSet<_>>();
    if ids.len() != ctx.created.len() || paragraph::occurrences(root, &ids) != ids.len() {
        return Err(BAD);
    }
    let gone = removed[old..]
        .iter()
        .map(String::as_str)
        .collect::<HashSet<_>>();
    if paragraph::occurrences(root, &gone) != 0 {
        return Err(BAD);
    }
    Ok(())
}
