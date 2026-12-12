//! Connection-local, bounded undo cursor over the store's real revision log.
//! Renderer-supplied inverse markup is never a snapshot or a write source.
use super::*;
use rusqlite::{OptionalExtension, params};

fn prepare(db: &Connection, row: i64, current: i64) -> Result<()> {
    db.execute_batch(
        "CREATE TEMP TABLE IF NOT EXISTS protyle_history(
        seq INTEGER PRIMARY KEY, note INTEGER NOT NULL, current INTEGER NOT NULL,
        version INTEGER NOT NULL, redo INTEGER NOT NULL, size INTEGER NOT NULL, ops TEXT NOT NULL)",
    )?;
    db.execute(
        "DELETE FROM temp.protyle_history WHERE note=?1 AND (current<>?2
        OR version NOT IN (SELECT revision FROM main.history WHERE note=?1))",
        (row, current),
    )?;
    Ok(())
}

pub(super) fn record(
    db: &Connection,
    row: i64,
    before: i64,
    after: i64,
    batch: &[Value],
) -> Result<()> {
    prepare(db, row, before)?;
    if batch
        .iter()
        .any(|tx| tx["undoOperations"].as_array().is_none_or(Vec::is_empty))
    {
        db.execute("DELETE FROM temp.protyle_history WHERE note=?", [row])?;
        return Ok(());
    }
    let forward: Vec<_> = batch
        .iter()
        .flat_map(|tx| tx["doOperations"].as_array().into_iter().flatten())
        .collect();
    let reverse: Vec<_> = batch
        .iter()
        .rev()
        .flat_map(|tx| tx["undoOperations"].as_array().into_iter().flatten())
        .collect();
    db.execute(
        "DELETE FROM temp.protyle_history WHERE note=? AND redo",
        [row],
    )?;
    db.execute(
        "UPDATE temp.protyle_history SET current=? WHERE note=?",
        (after, row),
    )?;
    let payload = serde_json::to_string(&(forward, reverse)).map_err(|_| BAD)?;
    db.execute(
        "INSERT INTO temp.protyle_history(note,current,version,redo,size,ops) VALUES(?,?,?,0,?,?)",
        params![row, after, before, payload.len(), payload],
    )?;
    // The regular history trigger keeps 30 versions. Half are reserved for
    // the new versions created by repeated undo. Evict whole document stacks
    // under global pressure to prevent ever skipping an intermediate edit.
    db.execute(
        "DELETE FROM temp.protyle_history WHERE note=?1 AND seq NOT IN
        (SELECT seq FROM temp.protyle_history WHERE note=?1 ORDER BY seq DESC LIMIT 15)",
        [row],
    )?;
    db.execute_batch(
        "DELETE FROM temp.protyle_history WHERE note IN (
        SELECT note FROM (SELECT note, sum(size) OVER (ORDER BY seq DESC) AS bytes,
        row_number() OVER (ORDER BY seq DESC) AS n FROM temp.protyle_history)
        WHERE bytes>16777216 OR n>256)",
    )?;
    Ok(())
}

fn state(db: &Connection, row: i64) -> Result<(bool, bool)> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM temp.protyle_history WHERE note=?1 AND NOT redo),
        EXISTS(SELECT 1 FROM temp.protyle_history WHERE note=?1 AND redo)",
        [row],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?)
}

fn envelope(data: Value, revision: i64) -> (Value, i64) {
    (json!({"code":0,"msg":"","data":data}), revision)
}

impl Store {
    pub fn renderer_history_for(
        &self,
        row: i64,
        path: &str,
        body: &Value,
        expected: i64,
    ) -> Result<(Value, i64)> {
        keys(body, &["rootID", "app", "session"])?;
        let root = native(required_string(body, "rootID")?)?;
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        if owner(&tx, root)? != row {
            return Err(Error::Conflict);
        }
        let note = self.get(row)?;
        let mut doc = raw_document(&tx, row)?;
        if note.trash
            || note.notebook_document
            || !note.structured
            || protected(&doc)
            || id(&doc) != root
        {
            return Err(UNSUPPORTED);
        }
        let replay = matches!(path, "/api/transactions/undo" | "/api/transactions/redo");
        if note.revision != expected {
            if replay {
                return Ok(envelope(
                    json!({"failed":true,"msg":"文档已变化，请重新加载"}),
                    expected,
                ));
            }
            return Err(Error::Conflict);
        }
        prepare(&tx, row, expected)?;
        let redo = match path {
            "/api/transactions/undoState" => {
                let (undo, redo) = state(&tx, row)?;
                tx.commit()?;
                return Ok(envelope(
                    json!({"canUndo":undo,"canRedo":redo,"peekMutatedRootIDs":undo.then_some([root])}),
                    expected,
                ));
            }
            "/api/transactions/clearHistory" => {
                tx.execute("DELETE FROM temp.protyle_history WHERE note=?", [row])?;
                tx.commit()?;
                return Ok(envelope(Value::Null, expected));
            }
            "/api/transactions/undo" => false,
            "/api/transactions/redo" => true,
            _ => return Err(UNSUPPORTED),
        };
        let top: Option<(i64, i64, String)> = tx
            .query_row(
                "SELECT seq,version,ops FROM temp.protyle_history WHERE note=? AND redo=?
            ORDER BY CASE WHEN redo THEN seq ELSE -seq END LIMIT 1",
                (row, redo),
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let Some((seq, version, raw)) = top else {
            tx.commit()?;
            return Ok(envelope(json!({"canUndo":false,"canRedo":false}), expected));
        };
        let mut pair: [Vec<Value>; 2] = serde_json::from_str(&raw).map_err(|_| BAD)?;
        if !redo {
            pair.swap(0, 1)
        }
        let [mut actions, reverse] = pair;
        // Verify the renderer would show exactly the trusted snapshot. A
        // malformed undo cannot introduce another ID or forged block text.
        let mut restore = || -> Result<i64> {
            if actions[0]["action"] != "setDocTitle" {
                let mut known = HashSet::new();
                let mut remaining = MAX_BYTES * 2;
                for action in &mut actions {
                    let group = action["blockIDs"].take();
                    action["retData"] = Value::Null;
                    let mut parsed = Operation::parse(action)?;
                    parsed.response["blockIDs"] = group;
                    let (reply, _) = apply(&tx, &mut doc, row, parsed, &mut known)?;
                    charge(&mut remaining, &reply)?;
                    *action = reply;
                }
            }
            let next = self.restore_revision(row, expected, version)?;
            let saved = raw_document(&tx, row)?;
            if actions[0]["action"] == "setDocTitle" {
                if actions[0]["retData"] != title::revision(&saved, &self.get(row)?.title)? {
                    return Err(BAD);
                }
            } else {
                verify(&doc, &saved)?;
            }
            Ok(next)
        };
        let Ok(next) = restore() else {
            return Ok(envelope(
                json!({"failed":true,"msg":"无法安全恢复该版本，请重新加载文档"}),
                expected,
            ));
        };
        tx.execute(
            "UPDATE temp.protyle_history SET redo=NOT redo,version=? WHERE seq=?",
            (expected, seq),
        )?;
        tx.execute(
            "UPDATE temp.protyle_history SET current=? WHERE note=?",
            (next, row),
        )?;
        prepare(&tx, row, next)?;
        let (can_undo, can_redo) = state(&tx, row)?;
        tx.commit()?;
        Ok(envelope(
            json!({"doOperations":actions,"undoOperations":reverse,"canUndo":can_undo,
            "canRedo":can_redo,"isUndo":!redo,"mutatedRootIDs":[root]}),
            next,
        ))
    }
}

fn verify(a: &Value, b: &Value) -> Result<()> {
    if a == b {
        return Ok(());
    }
    if id(a) != id(b)
        || a["Type"] != b["Type"]
        || a["Properties"]["fold"] != b["Properties"]["fold"]
        || a["ListData"]["Num"] != b["ListData"]["Num"]
        || (a["Type"] == "NodeTaskListItemMarker"
            && block_dom::task_marker(std::slice::from_ref(a))?
                != block_dom::task_marker(std::slice::from_ref(b))?)
    {
        return Err(BAD);
    }
    if matches!(
        a["Type"].as_str(),
        Some("NodeParagraph" | "NodeHeading" | "NodeCodeBlock" | "NodeMathBlock" | "NodeTable")
    ) {
        let projection = |node: &Value| -> Result<Value> {
            let mut p = block_dom::read::renderer_block(&super::renderer_image::render(node)?)?;
            p["Properties"]
                .as_object_mut()
                .ok_or(BAD)?
                .remove("updated");
            Ok(p)
        };
        if projection(a)? != projection(b)? {
            return Err(BAD);
        }
    } else {
        if children(a).len() != children(b).len() {
            return Err(BAD);
        }
        for (left, right) in children(a).iter().zip(children(b)) {
            verify(left, right)?
        }
    }
    Ok(())
}
