//! Update only references to the selected field. The caller owns the staged
//! documents and discards the entire transaction on any validation failure.
use super::fields::canonical;
use crate::{Error, Result};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

const INVALID: Error = Error::Invalid("数据库选项引用损坏或有歧义，无法安全更新");

struct Edit<'a> {
    field: &'a str,
    old: &'a str,
    replacement: Option<(&'a str, &'a str)>,
}

#[derive(PartialEq)]
enum Change {
    Same,
    Updated,
    Empty,
}

fn required(v: &Value) -> Result<&str> {
    v.as_str().filter(|s| !s.is_empty()).ok_or(INVALID)
}

fn items<'a>(owner: &'a mut Value, key: &str) -> Result<&'a mut [Value]> {
    match owner.get_mut(key) {
        None | Some(Value::Null) => Ok(&mut []),
        Some(Value::Array(items)) => Ok(items),
        _ => Err(INVALID),
    }
}

pub(super) fn simple_selection(value: &Value) -> bool {
    value.as_object().is_some_and(|object| {
        object
            .keys()
            .all(|key| matches!(key.as_str(), "content" | "color" | "resolvedColor"))
    })
}

impl Edit<'_> {
    fn selections(&self, value: &mut Value, template: bool) -> Result<Change> {
        if value.is_null() {
            return Ok(Change::Same);
        }
        if !canonical(value, &["type", "mSelect"]) {
            return Err(INVALID);
        }
        if !matches!(required(&value["type"])?, "select" | "mSelect") {
            return if value["mSelect"].is_null() {
                Ok(Change::Same)
            } else {
                Err(INVALID)
            };
        }
        if value["mSelect"].is_null() {
            return Ok(Change::Same);
        }
        let choices = value["mSelect"].as_array_mut().ok_or(INVALID)?;
        let mut names = HashSet::new();
        let mut index = None;
        for (i, item) in choices.iter().enumerate() {
            let name = required(&item["content"])?;
            if !canonical(item, &["content", "color", "resolvedColor"])
                || !names.insert(name)
                || item.get("color").is_some_and(|v| !v.is_string())
            {
                return Err(INVALID);
            }
            if name == self.old {
                index = Some(i);
            }
        }
        let Some(index) = index else {
            return Ok(Change::Same);
        };
        if let Some((name, color)) = self.replacement {
            if name != self.old && names.contains(name) {
                // SiYuan keeps the first item after replacing the name in
                // static defaults. A filter containing both operands would
                // yield duplicate values that subsequent edits cannot read.
                if !template {
                    return Err(Error::Invalid(
                        "同一筛选条件同时选择了两个选项，请先移除其中一个",
                    ));
                }
                let dest = choices
                    .iter()
                    .position(|v| v["content"] == name)
                    .ok_or(INVALID)?;
                let discard = dest.max(index);
                if !simple_selection(&choices[discard]) {
                    return Err(INVALID);
                }
                choices.remove(discard);
                if index > dest {
                    return Ok(Change::Updated);
                }
            }
            let item = &mut choices[index];
            if item["content"] == name && item["color"] == color {
                return Ok(Change::Same);
            }
            if item["color"] != color {
                item.as_object_mut().ok_or(INVALID)?.remove("resolvedColor");
            }
            item["content"] = json!(name);
            item["color"] = json!(color);
        } else {
            choices.remove(index);
            if choices.is_empty() {
                // Value.MSelect has omitempty in the native format.
                value.as_object_mut().ok_or(INVALID)?.remove("mSelect");
                return Ok(Change::Empty);
            }
        }
        Ok(Change::Updated)
    }

    fn node(&self, node: &mut Value, depth: usize) -> Result<Change> {
        if !canonical(
            node,
            &["filters", "column", "operator", "combination", "value"],
        ) || depth > 16
        {
            return Err(INVALID);
        }
        let string = |key: &str| node.get(key).map_or(Ok(""), |v| v.as_str().ok_or(INVALID));
        let logic = string("combination")?;
        let column = string("column")?;
        let op = string("operator")?;
        let nested = match &node["filters"] {
            Value::Null => false,
            Value::Array(list) => !list.is_empty(),
            _ => return Err(INVALID),
        };
        if !logic.is_empty() || nested {
            if !matches!(logic, "" | "and" | "or")
                || !column.is_empty()
                || !op.is_empty()
                || !node["value"].is_null()
            {
                return Err(INVALID);
            }
            return self.tree(node, "filters", depth + 1);
        }
        if column != self.field
            || node["value"].is_null()
            || (self.replacement.is_none() && matches!(op, "Is empty" | "Is not empty"))
        {
            return Ok(Change::Same);
        }
        self.selections(&mut node["value"], false)
    }

    // Keep an emptied subtree intact until its parent decides whether to
    // prune it. A conditional color must retain a nonmatching placeholder.
    fn tree(&self, owner: &mut Value, key: &str, depth: usize) -> Result<Change> {
        let Some(value) = owner.get_mut(key).filter(|v| !v.is_null()) else {
            return Ok(Change::Same);
        };
        let filters = value.as_array_mut().ok_or(INVALID)?;
        let mut remove = Vec::new();
        let mut changed = false;
        for (i, node) in filters.iter_mut().enumerate() {
            match self.node(node, depth)? {
                Change::Same => (),
                Change::Updated => changed = true,
                Change::Empty => remove.push(i),
            }
        }
        if remove.is_empty() {
            return Ok(if changed {
                Change::Updated
            } else {
                Change::Same
            });
        }
        if remove.len() == filters.len() {
            return Ok(Change::Empty);
        }
        let mut remove = remove.into_iter().peekable();
        let mut i = 0;
        filters.retain(|_| {
            let keep = remove.next_if_eq(&i).is_none();
            i += 1;
            keep
        });
        Ok(Change::Updated)
    }

    fn view(&self, view: &mut Value) -> Result<bool> {
        if !canonical(view, &["filters", "conditionalColors"]) {
            return Err(INVALID);
        }
        let state = self.tree(view, "filters", 0)?;
        if state == Change::Empty {
            view["filters"] = json!([{"combination":"and","column":"","operator":"","value":null}]);
        }
        let mut changed = state != Change::Same;
        for rule in items(view, "conditionalColors")? {
            if !canonical(rule, &["filter"]) || !rule["filter"].is_object() {
                return Err(INVALID);
            }
            changed |= self.node(&mut rule["filter"], 0)? != Change::Same;
        }
        Ok(changed)
    }

    fn templates(&self, doc: &mut Value, merge: bool) -> Result<bool> {
        let mut changed = false;
        for template in items(doc, "newItemTemplates")? {
            if !canonical(template, &["fieldValues"]) {
                return Err(INVALID);
            }
            if template["fieldValues"].is_null() {
                continue;
            }
            let fields = template["fieldValues"].as_object_mut().ok_or(INVALID)?;
            let Some(field) = fields.get_mut(self.field) else {
                continue;
            };
            if !canonical(field, &["mode", "value"]) {
                return Err(INVALID);
            }
            if required(&field["mode"])? != "static" {
                continue;
            }
            if !matches!(field["value"]["type"].as_str(), Some("select" | "mSelect")) {
                return Err(INVALID);
            }
            let state = self.selections(&mut field["value"], merge)?;
            changed |= state != Change::Same;
            if state == Change::Empty {
                fields.remove(self.field);
                if fields.is_empty() {
                    template
                        .as_object_mut()
                        .ok_or(INVALID)?
                        .remove("fieldValues");
                }
            }
        }
        Ok(changed)
    }

    fn fields(&self, doc: &mut Value, target: &str) -> Result<bool> {
        let columns = doc["keyValues"].as_array_mut().ok_or(INVALID)?;
        let mut relations = HashMap::new();
        let mut ids = HashSet::new();
        for column in columns.iter() {
            let key = &column["key"];
            let id = required(&key["id"])?;
            if !ids.insert(id) {
                return Err(INVALID);
            }
            if required(&key["type"])? == "relation" && !key["relation"].is_null() {
                let av = required(&key["relation"]["avID"])?;
                relations.insert(id.to_owned(), av == target);
            }
        }
        let mut changed = false;
        for column in columns {
            let key = &mut column["key"];
            let (kind, prop) = match key["type"].as_str() {
                Some("relation") if key["relation"]["avID"] == target => {
                    ("relation", "candidateFilters")
                }
                Some("rollup") if !key["rollup"]["filters"].is_null() => {
                    if key["rollup"]["filters"]
                        .as_array()
                        .is_some_and(Vec::is_empty)
                    {
                        continue;
                    }
                    let rel = required(&key["rollup"]["relationKeyID"])?;
                    if !*relations.get(rel).ok_or(INVALID)? {
                        continue;
                    }
                    ("rollup", "filters")
                }
                _ => continue,
            };
            let config = &mut key[kind];
            let state = self.tree(config, prop, 0)?;
            changed |= state != Change::Same;
            if state == Change::Empty {
                config.as_object_mut().ok_or(INVALID)?.remove(prop);
            }
        }
        Ok(changed)
    }
}

pub(super) fn rewrite(
    doc: &mut Value,
    source: bool,
    target: &str,
    field: &str,
    old: &str,
    replacement: Option<(&str, &str)>,
) -> Result<bool> {
    update(
        doc,
        source,
        target,
        Edit {
            field,
            old,
            replacement,
        },
        false,
    )
}

pub(super) fn merge(
    doc: &mut Value,
    source: bool,
    target: &str,
    field: &str,
    old: &str,
    replacement: (&str, &str),
) -> Result<bool> {
    update(
        doc,
        source,
        target,
        Edit {
            field,
            old,
            replacement: Some(replacement),
        },
        true,
    )
}

fn update(
    doc: &mut Value,
    source: bool,
    target: &str,
    edit: Edit<'_>,
    merge: bool,
) -> Result<bool> {
    let mut changed = edit.fields(doc, target)?;
    if source {
        changed |= edit.templates(doc, merge)?;
        for view in items(doc, "views")? {
            changed |= edit.view(view)?;
            // Older specs kept filters on the layout itself.
            for layout in ["table", "calendar", "list", "gallery", "kanban"] {
                if !view[layout].is_null() {
                    changed |= edit.view(&mut view[layout])?;
                }
            }
        }
    }
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn leaf() -> Value {
        json!({"column":"f","operator":"Contains","value":{"type":"mSelect",
            "mSelect":[{"content":"旧","color":"2","extra":3}]},"custom":"keep"})
    }

    fn sample() -> Value {
        let group = json!({"combination":"or","filters":[leaf()]});
        json!({
            "views":[{"filters":[group],"conditionalColors":[{"id":"color","filter":leaf(),
                "color":{"content":"旧","color":"5"}}]}, {"gallery":{"filters":[leaf()]}}],
            "newItemTemplates":[{"id":"t","fieldValues":{"f":{"mode":"static","value":leaf()["value"]}}}],
            "keyValues":[
                {"key":{"type":"rollup","id":"roll","rollup":{"relationKeyID":"r","keyID":"other","filters":[group]}}},
                {"key":{"type":"relation","id":"r","relation":{"avID":"db","candidateFilters":[leaf()],"extra":8}}},
                {"key":{"type":"relation","id":"other","relation":{"avID":"unrelated","candidateFilters":[leaf()]}}},
                {"key":{"type":"rollup","id":"skip","rollup":{"relationKeyID":"other","keyID":"f","filters":[group]}}}
            ]
        })
    }

    #[test]
    fn rename_and_recolor_preserve_metadata_and_scope() {
        for name in ["旧", "新"] {
            let original = sample();
            let mut doc = original.clone();
            let change = Some((name, "3"));
            assert!(rewrite(&mut doc, true, "db", "f", "旧", change).unwrap());
            for value in [
                &doc["views"][0]["filters"][0]["filters"][0]["value"],
                &doc["views"][0]["conditionalColors"][0]["filter"]["value"],
                &doc["views"][1]["gallery"]["filters"][0]["value"],
                &doc["newItemTemplates"][0]["fieldValues"]["f"]["value"],
                &doc["keyValues"][0]["key"]["rollup"]["filters"][0]["filters"][0]["value"],
                &doc["keyValues"][1]["key"]["relation"]["candidateFilters"][0]["value"],
            ] {
                assert_eq!(
                    value["mSelect"][0],
                    json!({"content":name,"color":"3","extra":3})
                );
            }
            assert_eq!(
                doc["views"][0]["conditionalColors"][0]["color"]["color"],
                "5"
            );
            assert_eq!(doc["keyValues"][2], original["keyValues"][2]);
            assert_eq!(doc["keyValues"][3], original["keyValues"][3]);
            let before = doc.clone();
            assert!(!rewrite(&mut doc, true, "db", "f", "旧", change).unwrap());
            assert_eq!(doc, before);
        }
    }

    #[test]
    fn external_database_only_changes_filters_targeting_the_source() {
        let mut doc = sample();
        let mut expected = doc.clone();
        expected["keyValues"][0]["key"]["rollup"]
            .as_object_mut()
            .unwrap()
            .remove("filters");
        expected["keyValues"][1]["key"]["relation"]
            .as_object_mut()
            .unwrap()
            .remove("candidateFilters");
        assert!(rewrite(&mut doc, false, "db", "f", "旧", None).unwrap());
        assert_eq!(doc, expected);
        assert!(!rewrite(&mut doc, false, "db", "f", "旧", None).unwrap());
        assert_eq!(doc, expected);
    }

    #[test]
    fn delete_keeps_rule_placeholder_and_partial_selections() {
        let mut doc = sample();
        let mut partial = leaf();
        partial["value"]["mSelect"]
            .as_array_mut()
            .unwrap()
            .push(json!({"content":"留","color":"1"}));
        let mut other = leaf();
        other["column"] = json!("other");
        let mut unary = leaf();
        unary["operator"] = json!("Is empty");
        doc["views"][1]["gallery"]["filters"] = json!([{"combination":"and",
            "filters":[leaf(),other,{"combination":"or","filters":[leaf()]},partial,unary]}]);
        assert!(rewrite(&mut doc, true, "db", "f", "旧", None).unwrap());
        assert_eq!(
            doc["views"][0]["filters"],
            json!([{"combination":"and","column":"","operator":"","value":null}])
        );
        let rule = &doc["views"][0]["conditionalColors"][0];
        assert_eq!(rule["filter"]["value"], json!({"type":"mSelect"}));
        assert_eq!(rule["filter"]["custom"], "keep");
        assert_eq!(rule["id"], "color");
        assert_eq!(doc["newItemTemplates"][0], json!({"id":"t"}));
        partial["value"]["mSelect"]
            .as_array_mut()
            .unwrap()
            .remove(0);
        assert_eq!(
            doc["views"][1]["gallery"]["filters"][0]["filters"],
            json!([other, partial, unary])
        );
    }

    #[test]
    fn reject_ambiguous_references_and_malformed_filters() {
        for (path, bad) in [
            ("/keyValues/2/key/id", json!("r")),
            ("/keyValues/0/key/rollup/relationKeyID", json!("missing")),
            ("/keyValues/1/key/relation/candidateFilters", json!({})),
            ("/views/0/filters/0/combination", json!("unknown")),
            (
                "/views/0/conditionalColors/0/filter/value/mSelect",
                json!([null]),
            ),
            (
                "/newItemTemplates/0/fieldValues/f/value/mSelect",
                json!([{"content":"旧"},{"content":"旧"}]),
            ),
        ] {
            let mut doc = sample();
            *doc.pointer_mut(path).unwrap() = bad;
            assert!(
                rewrite(&mut doc, true, "db", "f", "旧", None).is_err(),
                "{path}"
            );
        }
    }
}
