//! Preview native editing operations. No persistent tree or transaction is
//! modified. Only the safe BlockDOM renderer is allowed to produce a payload.
use super::{
    load,
    order::{Position, children, heading_range, id, is_block, locate},
    page, required_string,
};
use crate::{Error, Result, block_dom, blocks};
use rusqlite::Connection;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashSet;

const LIMIT: Error = Error::Invalid("标题事务预览超出限制");
const CONVERSION: Error = Error::Invalid("invalid heading conversion parameters");

fn fail(message: impl Into<String>) -> Error {
    Error::Api {
        code: -1,
        msg: message.into(),
        data: json!({"closeTimeout":7000}),
    }
}
fn level(node: &Value) -> i64 {
    if node["Type"] != "NodeHeading" {
        return 0;
    }
    node["HeadingLevel"]
        .as_i64()
        .filter(|i| (1..=6).contains(i))
        .unwrap_or(0)
}
fn folded(n: &Value) -> bool {
    n["Properties"]["fold"] == "1" && n["Properties"]["heading-fold"] != "1"
}
fn expand(node: &mut Value, deep: bool) {
    if let Some(attrs) = node.get_mut("Properties").and_then(Value::as_object_mut) {
        attrs.remove("fold");
        attrs.remove("heading-fold");
    }
    if deep && let Some(children) = node.get_mut("Children").and_then(Value::as_array_mut) {
        for child in children {
            expand(child, true)
        }
    }
}

fn operation(action: &str, key: &str) -> Value {
    json!({"action":action,"data":null,"id":key,"rootID":"","parentID":"","previousID":"","nextID":"",
        "retData":null,"blockIDs":null,"blockID":"","deckID":"","avID":"","srcIDs":null,"srcs":null,
        "isDetached":false,"name":"","type":"","format":"","keyID":"","rowID":"","isTwoWay":false,
        "backRelationKeyID":"","removeDest":false,"layout":"","groupID":"","targetGroupID":"","viewID":"",
        "ignoreDefaultFill":false,"context":null})
}
#[derive(Default)]
struct Plan {
    forward: Vec<Value>,
    reverse: Vec<Value>,
    size: usize,
}
impl Plan {
    fn push(&mut self, op: Value, undo: Value) -> Result<()> {
        self.size += op.to_string().len() + undo.to_string().len();
        if self.size > 16 << 20 || self.forward.len() >= 4096 {
            return Err(LIMIT);
        }
        self.forward.push(op);
        self.reverse.push(undo);
        Ok(())
    }
    fn finish(self) -> Value {
        let mut data = json!({"timestamp":0,"doOperations":null,"undoOperations":null});
        if !self.forward.is_empty() {
            data["doOperations"] = Value::Array(self.forward);
            data["undoOperations"] = Value::Array(self.reverse);
        }
        data
    }
}

fn folds(pos: Position, scope: &str) -> Result<Value> {
    let mut stack: Vec<&Value> = vec![];
    let mut headings = vec![];
    let current = pos.node();
    let mut parent = "";
    for n in pos.siblings.iter().filter(|n| level(n) > 0) {
        while stack.last().is_some_and(|h| level(h) >= level(n)) {
            stack.pop();
        }
        let p = stack.last().map_or("", |n| id(n));
        if id(n) == id(current) {
            parent = p;
        }
        headings.push((n, p));
        stack.push(n);
    }
    let selected = match scope {
        "children" if folded(current) => vec![current],
        "children" => headings
            .into_iter()
            .filter(|(_, p)| *p == id(current))
            .map(|(n, _)| n)
            .collect(),
        "siblings" => headings
            .into_iter()
            .filter(|(n, p)| *p == parent && level(n) == level(current))
            .map(|(n, _)| n)
            .collect(),
        _ => return Err(fail("invalid heading fold scope")),
    };
    let fold = selected.iter().any(|n| !folded(n));
    let (do_op, undo_op) = if fold {
        ("foldHeading", "unfoldHeading")
    } else {
        ("unfoldHeading", "foldHeading")
    };
    let mut plan = Plan::default();
    for n in selected.into_iter().rev().filter(|n| folded(n) != fold) {
        plan.push(operation(do_op, id(n)), operation(undo_op, id(n)))?;
    }
    Ok(plan.finish())
}

fn section(pos: Position<'_>) -> impl Iterator<Item = &Value> {
    std::iter::once(pos.node()).chain(heading_range(pos).iter().filter(|n| is_block(n)))
}
fn preview(db: &Connection, pos: Position, parent: &str, insert: bool) -> Result<Value> {
    let hidden = page::hidden(pos.siblings);
    let timestamp: String = db.query_row(
        "SELECT strftime('%Y%m%d%H%M%S','now','localtime')",
        [],
        |r| r.get(0),
    )?;
    let mut plan = Plan::default();
    let mut index = pos.at;
    let mut previous = pos.siblings[..pos.at]
        .iter()
        .rev()
        .find(|n| is_block(n))
        .map_or("", id);
    let mut generated = HashSet::new();
    for node in section(pos) {
        let mut n = node.clone();
        if insert {
            let key = blocks::new_id(db, &timestamp)?;
            if !generated.insert(key.clone()) || super::exists(db, &key)? {
                return Err(Error::Conflict);
            }
            n["ID"] = key.clone().into();
            if let Some(props) = n.get_mut("Properties").and_then(Value::as_object_mut) {
                props.insert("id".into(), key.into());
            }
        }
        let remove = operation("delete", id(&n));
        let mut add = operation("insert", id(&n));
        add["data"] = block_dom::render(&n)?.into();
        if insert {
            add["context"] = json!({"ignoreProcess":"true"});
            plan.push(add, remove)?;
        } else {
            while index < pos.siblings.len() && !std::ptr::eq(node, &pos.siblings[index]) {
                index += 1;
            }
            add["parentID"] = parent.into();
            add["previousID"] = previous.into();
            if hidden.get(index).is_some_and(Option::is_some) {
                add["context"] = json!({"ignoreProcess":"true"});
            }
            plan.push(remove, add)?;
            previous = id(node);
        }
    }
    Ok(plan.finish())
}

// Scan once per physical container. A section's heading covers all
// subsequent higher levels, including headings in nested containers.
fn collect<'a>(
    nodes: &'a [Value],
    chosen: &impl Fn(&Value) -> bool,
    inherited: bool,
    out: &mut Vec<(&'a Value, bool)>,
) {
    let mut active = 0;
    for n in nodes {
        let l = level(n);
        if l > 0 {
            if l <= active {
                active = 0;
            }
            if active == 0 && chosen(n) {
                active = l;
            }
            out.push((n, inherited || active > 0));
        }
        collect(children(n), chosen, inherited || active > 0, out)
    }
}

fn change(
    db: &Connection,
    root: &Value,
    targets: Vec<&Value>,
    open: Vec<&str>,
    diff: i64,
    full: bool,
) -> Result<Value> {
    let counts = page::ref_counts(db, id(root))?;
    let mut plan = Plan::default();
    for key in &open {
        plan.forward.push(operation("unfoldHeading", key));
    }
    let render = |n: &Value| -> Result<Value> {
        let mut op = operation("update", id(n));
        op["data"] = block_dom::render_page(&[n], 1, &counts, None, None)?.into();
        if full {
            op["context"] = json!({"headingBatchRootID":id(root)})
        }
        Ok(op)
    };
    let opened: HashSet<_> = open.iter().copied().collect();
    for target in targets {
        let mut n = target.clone();
        if opened.contains(id(target)) {
            expand(&mut n, false)
        }
        let undo = render(&n)?;
        n["HeadingLevel"] = (level(target) + diff).clamp(1, 6).into();
        plan.push(render(&n)?, undo)?;
    }
    for key in open {
        plan.reverse.push(operation("foldHeading", key));
    }
    Ok(plan.finish())
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Conversion {
    id: Option<String>,
    notebook: Option<String>,
    source: Option<i64>,
    target: Option<i64>,
    with_subheadings: Option<bool>,
}
fn document(db: &Connection, body: &Value) -> Result<Value> {
    let request = Conversion::deserialize(body).map_err(|_| CONVERSION)?;
    let key = request.id.unwrap_or_default();
    let source = request.source.unwrap_or_default();
    let target = request.target.unwrap_or_default();
    if key.is_empty()
        || !(0..=6).contains(&source)
        || !(0..=6).contains(&target)
        || (source == 0) != (target == 0)
    {
        return Err(CONVERSION);
    }
    let doc = load(db, &key)?
        .filter(|d| {
            id(&d.root) == key
                && request
                    .notebook
                    .as_deref()
                    .is_none_or(|s| s.is_empty() || s == d.book)
        })
        .ok_or(Error::Invalid("tree not found"))?;
    let mut counts = [0usize; 6];
    let mut with = [0usize; 6];
    let mut transaction = Value::Null;
    for l in 1..=6 {
        let mut nodes = vec![];
        collect(children(&doc.root), &|n| level(n) == l, false, &mut nodes);
        let i = l as usize - 1;
        counts[i] = nodes.iter().filter(|(n, _)| level(n) == l).count();
        with[i] = nodes.iter().filter(|(_, inside)| *inside).count();
        if l == source && target != source && counts[i] > 0 {
            let targets = nodes
                .into_iter()
                .filter(|(n, inside)| {
                    *inside && (request.with_subheadings == Some(true) || level(n) == source)
                })
                .map(|(n, _)| n)
                .collect();
            transaction = change(db, &doc.root, targets, vec![], target - source, true)?;
        }
    }
    Ok(
        json!({"counts":counts,"withSubheadingCounts":with,"title":doc.title,"transaction":transaction}),
    )
}

fn batch(db: &Connection, v: &Value) -> Result<Value> {
    let to = v["level"]
        .as_f64()
        .ok_or(Error::Invalid("Field [level] should be of type [Number]"))? as i64;
    let ids = if let Some(a) = v["ids"].as_array() {
        if a.len() > 500 {
            return Err(LIMIT);
        }
        a.iter()
            .map(|k| {
                k.as_str()
                    .ok_or(Error::Invalid("Field [ids] should contain strings"))
            })
            .collect::<Result<Vec<_>>>()?
    } else {
        vec![
            v["id"]
                .as_str()
                .ok_or(Error::Invalid("Field [id] should be of type [String]"))?,
        ]
    };
    if ids.is_empty() || !(1..=6).contains(&to) {
        return Ok(Value::Null);
    }
    let doc = load(db, ids[0])?.ok_or_else(|| fail("tree not found"))?;
    let mut selected = HashSet::new();
    let mut open = vec![];
    let mut same = None;
    for key in ids {
        if !selected.insert(key) {
            continue;
        }
        if key == id(&doc.root) {
            return Ok(Value::Null);
        }
        let mut path = vec![];
        if !locate(children(&doc.root), key, &mut path) {
            return Err(fail(format!("Content block with id [{key}] not found")));
        }
        let pos = path.last().ok_or(LIMIT)?;
        let l = level(pos.node());
        let parent = (pos.siblings.as_ptr(), l);
        if l == 0 || same.replace(parent).is_some_and(|s| s != parent) {
            return Ok(Value::Null);
        }
        if folded(pos.node()) {
            open.push(key);
        }
    }
    let diff = to - same.ok_or(LIMIT)?.1;
    if diff == 0 {
        return Ok(Value::Null);
    }
    let mut nodes = vec![];
    collect(
        children(&doc.root),
        &|n| selected.contains(id(n)),
        false,
        &mut nodes,
    );
    let targets = nodes
        .into_iter()
        .filter(|(_, inside)| *inside)
        .map(|(n, _)| n)
        .collect();
    change(db, &doc.root, targets, open, diff, false)
}

pub(super) fn query(db: &Connection, path: &str, body: &Value) -> Result<Value> {
    match path {
        "/api/block/getDocHeadingLevelTransaction" => return document(db, body),
        "/api/block/getHeadingLevelTransaction" => return batch(db, body),
        _ => {}
    }
    let key = required_string(body, "id")?;
    let dom = path.ends_with("ChildrenDOM");
    let fold = path.ends_with("FoldTransaction");
    let scope = if fold {
        required_string(body, "scope")?
    } else {
        ""
    };
    let remove = if dom && body.get("removeFoldAttr").is_some() {
        super::optional_bool(body, "removeFoldAttr")?
    } else {
        true
    };
    let Some(doc) = load(db, key)? else {
        return if dom {
            Ok(json!(""))
        } else {
            Err(fail("tree not found"))
        };
    };
    let mut route = vec![];
    locate(children(&doc.root), key, &mut route);
    let Some(pos) = route.pop().filter(|p| level(p.node()) > 0) else {
        return Ok(if dom {
            json!("")
        } else if fold {
            Plan::default().finish()
        } else {
            Value::Null
        });
    };
    if dom {
        let mut nodes = section(pos).cloned().collect::<Vec<_>>();
        if remove {
            for n in &mut nodes {
                expand(n, true);
            }
        }
        return Ok(block_dom::render_section(&nodes, (!remove).then_some(key))?.into());
    }
    if fold {
        return folds(pos, scope);
    }
    preview(
        db,
        pos,
        route.last().map_or(id(&doc.root), |p| id(p.node())),
        path.ends_with("InsertTransaction"),
    )
}
