//! Protyle AV batches are private to the renderer. They are never dispatched
//! through the generic read-only API, and cannot mix workspaces or text edits.
use super::*;
use crate::Store;
use rusqlite::{Transaction, TransactionBehavior};

const BAD: Error = Error::Invalid("数据库事务载体、参数或操作不受支持");

fn keys(v: &Value, allowed: &str) -> Result<()> {
    if v.as_object()
        .ok_or(BAD)?
        .keys()
        .all(|key| allowed.split_ascii_whitespace().any(|k| k == key))
    {
        Ok(())
    } else {
        Err(BAD)
    }
}

pub(super) fn op_response(op: &Value, av: &Database) -> Result<Value> {
    let mut out = json!({
        "action":"","data":null,"id":"","rootID":"","parentID":"","previousID":"","nextID":"",
        "retData":null,"blockIDs":null,"blockID":"","deckID":"","avID":"","srcIDs":null,
        "srcs":null,"isDetached":false,"name":"","type":"","format":"","keyID":"","rowID":"",
        "isTwoWay":false,"backRelationKeyID":"","removeDest":false,"layout":"",
        "groupID":"","targetGroupID":"","viewID":"","ignoreDefaultFill":false,"context":null
    });
    for (key, value) in op.as_object().ok_or(BAD)? {
        if value.is_null() && out.get(key).is_some() {
            continue;
        }
        match key.as_str() {
            "data" => {}
            "action" | "name" | "type" | "format" if value.is_string() => {}
            "id" | "avID" | "keyID" | "rowID" | "previousID" | "blockID" | "viewID" | "groupID"
            | "targetGroupID"
                if value.as_str().is_some_and(|s| s.is_empty() || valid(s)) => {}
            "cellUpdates" | "srcIDs" | "srcs" if value.is_array() => {}
            "context"
                if value.as_object().is_some_and(|map| {
                    map.len() <= 32
                        && map.iter().all(|(k, v)| {
                            k.len() <= 128 && v.as_str().is_some_and(|s| s.len() <= 512)
                        })
                }) => {}
            _ if out.get(key) == Some(value) => continue,
            _ => return Err(BAD),
        }
        out[key] = value.clone()
    }
    let action = text(&out["action"]);
    if !text(&out["groupID"]).is_empty()
        && !matches!(
            action,
            "sortAttrViewRow"
                | "insertAttrViewBlock"
                | "updateAttrViewCell"
                | "updateAttrViewCells"
        )
        || !text(&out["targetGroupID"]).is_empty() && action != "sortAttrViewRow"
    {
        return Err(BAD);
    }
    match action {
        "doUpdateUpdated" => {
            if !av.carriers.iter().any(|c| out["id"] == c.id) || !text(&out["avID"]).is_empty() {
                return Err(BAD);
            }
        }
        "setAttrViewName" if out["id"] == av.doc["id"] && text(&out["avID"]).is_empty() => {}
        _ if action.contains("AttrView") && out["avID"] == av.doc["id"] => {}
        _ => return Err(BAD),
    }
    if !text(&out["blockID"]).is_empty() && !av.carriers.iter().any(|c| out["blockID"] == c.id) {
        return Err(BAD);
    }
    Ok(out)
}

impl Store {
    /// The same snapshot supplies Protyle's envelope and the private write
    /// precondition. The latter must never be accepted from the JS payload.
    pub fn renderer_av_render(&self, body: &Value) -> Result<(Value, i64)> {
        let tx = self.0.unchecked_transaction()?;
        let (data, revision) = render::render(&tx, body)?;
        Ok((json!({"code":0,"msg":"","data":checked(data)?}), revision))
    }

    pub fn renderer_av_transactions_for(
        &self,
        av_id: &str,
        body: &Value,
        expected_revision: i64,
    ) -> Result<(Value, i64)> {
        keys(body, "reqId app session transactions")?;
        if !valid(av_id) || body.to_string().len() > 4 << 20 {
            return Err(BAD);
        }
        for k in ["app", "session"] {
            if !body[k].is_null() && body[k].as_str().is_none_or(|s| s.len() > 256) {
                return Err(BAD);
            }
        }
        let request_id = body["reqId"]
            .as_u64()
            .filter(|n| *n < (1 << 53))
            .ok_or(BAD)?;
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        let catalog = Catalog::read(&tx)?;
        let mut budget = 64 << 20;
        let av = catalog.get(&tx, av_id, &mut budget)?.ok_or(UNAVAILABLE)?;
        if av.revision != expected_revision {
            return Err(Error::Conflict);
        }
        let bytes = av.doc.to_string().len();
        let mut revision = expected_revision;
        let mut response = vec![];
        let mut actions = 0;
        let mut count = 256usize;
        let batches = body["transactions"]
            .as_array()
            .filter(|v| !v.is_empty() && v.len() <= 64)
            .ok_or(BAD)?;
        let mut choices = HashMap::new();
        for batch in batches {
            keys(batch, "timestamp doOperations undoOperations")?;
            let mut result =
                json!({"timestamp":request_id,"doOperations":null,"undoOperations":null});
            for key in ["doOperations", "undoOperations"] {
                let apply = key == "doOperations";
                if !apply && batch[key].is_null() {
                    continue;
                }
                let ops = batch[key].as_array().ok_or(BAD)?;
                if apply && ops.is_empty() {
                    return Err(BAD);
                }
                count = count.checked_sub(ops.len()).ok_or(LIMIT)?;
                let mut values = vec![];
                for op in ops {
                    let mut output = op_response(op, &av)?;
                    if apply {
                        let action = text(&output["action"]);
                        let block = text(&output["blockID"]);
                        if action == "doUpdateUpdated" {
                            // A carrier timestamp belongs to the note revision,
                            // not this resource. Validate and echo the UI hint.
                            let stamp = field(&output, "data")?;
                            if !output["data"].is_null()
                                && !stamp.is_empty()
                                && (stamp.len() != 14 || !stamp.bytes().all(|b| b.is_ascii_digit()))
                            {
                                return Err(BAD);
                            }
                        } else if action == "setAttrViewBlockView" {
                            let selected = text(&output["id"]);
                            if block.is_empty() || selected.is_empty() {
                                return Err(BAD);
                            }
                            av.current(block, selected)?;
                            choices.insert(block.to_owned(), selected.to_owned());
                            actions += 1;
                        } else {
                            let mut selected = text(&output["viewID"]);
                            if selected.is_empty()
                                && let Some(v) = choices.get(block)
                            {
                                selected = v
                            }
                            let view = av.current(block, selected)?;
                            // Bound repeated JSON parsing and any dependency scans
                            // for multi-operation pastes.
                            budget = budget.checked_sub(bytes).ok_or(LIMIT)?;
                            let (next, ret) =
                                self.renderer_av_op(av.file, revision, text(&view["id"]), &output)?;
                            if action == "sortAttrViewRow"
                                && output["data"].get("validateGroup").is_some()
                                && !rows(&output["data"]["rowOrder"]["sorts"]).is_empty()
                            {
                                let fresh =
                                    catalog.get(&tx, av_id, &mut budget)?.ok_or(UNAVAILABLE)?;
                                let candidate = fresh.current(block, text(&view["id"]))?;
                                order::verify(&fresh, candidate, &output["data"])?;
                            }
                            revision = next;
                            output["retData"] = ret;
                            actions += 1;
                        }
                    }
                    values.push(output)
                }
                result[key] = Value::Array(values)
            }
            response.push(result)
        }
        if actions == 0 {
            return Err(BAD);
        }
        let current = catalog
            .get(&tx, av_id, &mut (16 << 20))?
            .ok_or(UNAVAILABLE)?;
        if current.file != av.file || current.revision != revision {
            return Err(Error::Conflict);
        }
        tx.commit()?;
        Ok((json!({"code":0,"msg":"","data":response}), revision))
    }
}
