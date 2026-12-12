// Built-in SiYuan basic QA sources reference blocks; they never own note text.
// Both directional cards exist from creation. Toggling direction only changes
// generationStatus; existing reviewState, memberships and history stay intact.
use super::{
    Journal, Store, Target, canonical_digest, invalid, review, seal, session::entity, stable_id,
    text,
};
use crate::{Error, Result};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

// DeterministicID("builtin", "basic-qa-...") from kernel/flashcard/basic.go.
pub(super) const SCHEMA: &str = "1e61a4dc-cab8-5b8e-8bf8-8fbb7827e32e";
pub(super) const PROMPT: &str = "38d05c6c-fc5a-5efa-a5e2-b87d89a0ca5d";
pub(super) const ANSWER: &str = "7c32dfa0-6e1e-58af-9af9-cfec160b59f5";
pub(super) const FORWARD: &str = "bb4fda56-8aa7-5ea3-9217-c0e68f4fc6a0";
pub(super) const REVERSE: &str = "043166e7-4a1c-5b9c-98b1-913ad640e320";

#[derive(Debug, Serialize, Deserialize, Copy, Clone, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    Forward,
    Reverse,
    Bidirectional,
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Pick {
    pub note: i64,
    pub revision: i64,
    pub block: String,
}
#[derive(Debug, Serialize)]
pub struct CardBlock {
    pub pick: Pick,
    pub preview: String,
}
impl CardBlock {
    pub(super) fn new(note: i64, revision: i64, block: &str, value: &str) -> Self {
        Self {
            pick: Pick {
                note,
                revision,
                block: block.into(),
            },
            preview: value.chars().take(140).collect(),
        }
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QaEdit {
    pub book: i64,
    pub stamp: String,
    pub existing: Option<Target>,
    pub blocks: Vec<Pick>,
    pub direction: Direction,
}

pub(super) fn plain(node: &Value) -> bool {
    matches!(node["Type"].as_str(), Some("NodeParagraph" | "NodeHeading"))
        && node["Children"].as_array().is_some_and(|items| {
            items.iter().all(|c| {
                matches!(
                    c["Type"].as_str(),
                    Some(
                        "NodeText"
                            | "NodeTextMark"
                            | "NodeKramdownSpanIAL"
                            | "NodeHardBreak"
                            | "NodeSoftBreak"
                    )
                )
            })
        })
}

fn variants(sid: &str) -> [(Direction, &'static str, &'static str, String); 2] {
    [
        (Direction::Forward, "forward", FORWARD),
        (Direction::Reverse, "reverse", REVERSE),
    ]
    .map(|(direction, name, tid)| {
        (
            direction,
            name,
            tid,
            stable_id(&["generated-card", sid, tid, name]),
        )
    })
}

pub(super) fn directions(j: &Journal, id: &str) -> Result<(Option<Direction>, Option<Direction>)> {
    let source = j.get("card", id).ok_or_else(invalid)?["sourceID"]
        .as_str()
        .ok_or_else(invalid)?;
    let mut active = None;
    let mut removed = None;
    for (d, _, _, cid) in variants(source) {
        match j
            .get("card", &cid)
            .and_then(|v| v["generationStatus"].as_str())
        {
            Some("active") => {
                active = Some(if active.is_some() {
                    Direction::Bidirectional
                } else {
                    d
                })
            }
            Some("deleted") => removed = Some(d),
            _ => {}
        }
    }
    Ok((active, removed))
}

// Match the stock operation identity AND digest, so a later SiYuan writer
// recognizes an already-installed schema. Never overwrite custom templates.
fn ensure_basic(j: &Journal) -> Result<Option<(String, Value)>> {
    let schema = json!({"id":SCHEMA,"name":"Basic","builtinType":"basic-qa","createdAt":0,"updatedAt":0,
        "fields":[{"id":PROMPT,"name":"Prompt","type":"block","required":true,"sort":0},
        {"id":ANSWER,"name":"Answer","type":"block","required":true,"sort":1}],"templateIDs":[FORWARD,REVERSE]});
    let template = |id: &str, name: &str, first: &str, last: &str| {
        json!({"id":id,"name":name,"schemaID":SCHEMA,
        "generationRule":{"mode":"static","variantKey":name.to_ascii_lowercase()},
        "frontSpec":{"type":"field","fieldID":first},"backSpec":{"type":"fields","fieldIDs":[first,last]},
        "contextPolicy":{"breadcrumb":true,"documentTitle":true},"answerMode":"reveal","enabled":true})
    };
    let op = "builtin-basic-v2:d66d5ced-3c96-5066-930b-bf7fda8ca5e5";
    let mut changes = vec![];
    for (kind, id, p) in [
        ("cardSchema", SCHEMA, schema),
        (
            "cardTemplate",
            FORWARD,
            template(FORWARD, "Forward", PROMPT, ANSWER),
        ),
        (
            "cardTemplate",
            REVERSE,
            template(REVERSE, "Reverse", ANSWER, PROMPT),
        ),
    ] {
        if !j.entries.contains_key(&(kind.into(), id.into())) {
            changes.push(entity(op, kind, id, None, &p, 0));
        } else if j.get(kind, id) != Some(&p) {
            return Err(Error::Invalid(
                "内置问答模板有自定义内容或冲突，请在思源中管理",
            ));
        }
    }
    if changes.is_empty() {
        return Ok(None);
    }
    let changes = Value::Array(changes);
    if canonical_digest(changes.clone())
        != "6b79766a2e89587346dd7beb37d42ba0ec4386cf677b626c76dd800c7067243c"
    {
        return Err(Error::Invalid("内置问答模板不完整或与原版摘要不符"));
    }
    Ok(Some((op.into(), changes)))
}

fn reference(source: &str, block: &str, index: usize) -> (String, Value) {
    let (field, role) = if index == 0 {
        (PROMPT, "front")
    } else {
        (ANSWER, "back")
    };
    let id = stable_id(&["basic-card-source-ref", source, field, block]);
    let payload = json!({"id":id,"sourceID":source,"entityType":"block","entityID":block,"fieldID":field,
        "role":role,"sort":index,"required":true});
    (id, payload)
}

fn update_refs(
    j: &Journal,
    sid: &str,
    edit: &QaEdit,
    op: &str,
    at: i64,
    changes: &mut Vec<Value>,
) -> Result<String> {
    let mut refs = BTreeMap::new();
    for ((kind, id), heads) in &j.entries {
        if kind != "cardSourceRef" {
            continue;
        }
        for r in heads
            .values()
            .filter(|r| !r.deleted && r.payload["sourceID"] == sid)
        {
            let p = &r.payload;
            if heads.len() != 1
                || reference(
                    sid,
                    p["entityID"].as_str().ok_or_else(invalid)?,
                    p["sort"].as_u64().ok_or_else(invalid)? as usize,
                )
                .0 != *id
            {
                return Err(invalid());
            }
            refs.insert(id.as_str(), r);
        }
    }
    let mut primary = String::new();
    for (index, pick) in edit.blocks.iter().enumerate() {
        let (id, mut payload) = reference(sid, &pick.block, index);
        if index == 0 {
            primary = id.clone();
        }
        let current = j.head("cardSourceRef", &id);
        if let Some(old) = refs.remove(id.as_str()) {
            if old.payload["sort"] == index {
                continue;
            }
            payload = old.payload.clone();
            payload["sort"] = json!(index);
        } else if j
            .entries
            .contains_key(&("cardSourceRef".into(), id.clone()))
            && !current.is_some_and(|r| r.deleted)
        {
            return Err(invalid());
        }
        changes.push(entity(
            op,
            "cardSourceRef",
            &id,
            current.map(|r| r.revision.as_str()),
            &payload,
            at,
        ));
    }
    for (id, r) in refs {
        if r.payload.as_object().is_none_or(|o| o.len() != 8) {
            return Err(Error::Invalid("来源引用含扩展属性，无法安全移除"));
        }
        let mut change = entity(op, "cardSourceRef", id, Some(&r.revision), &json!({}), at);
        change["revision"]["deleted"] = json!(true);
        changes.push(change);
    }
    Ok(primary)
}

fn update_cards(
    j: &Journal,
    sid: &str,
    edit: &QaEdit,
    op: &str,
    at: i64,
    changes: &mut Vec<Value>,
) -> Result<Vec<String>> {
    let mut touched = vec![];
    for (direction, name, tid, id) in variants(sid) {
        let enabled = edit.direction == direction || edit.direction == Direction::Bidirectional;
        let status = if enabled {
            "active"
        } else {
            "disabledByTemplate"
        };
        if edit.existing.is_none() {
            if ["card", "reviewState"]
                .iter()
                .any(|kind| j.entries.contains_key(&((*kind).into(), id.clone())))
            {
                return Err(invalid());
            }
            let card = json!({"id":id,"sourceID":sid,"templateID":tid,"variantKey":name,"variantData":{"mode":"static"},
                "generationStatus":status,"flag":0,"createdAt":at,"updatedAt":at});
            let state = json!({"cardID":id,"state":"new","due":at,"stability":0,"difficulty":0,"elapsedDays":0,"scheduledDays":0,
                "reps":0,"lapses":0,"suspended":false,"stateRevisionID":stable_id(&["entity-revision",op,"reviewState",&id])});
            changes.push(entity(op, "card", &id, None, &card, at));
            changes.push(entity(op, "reviewState", &id, None, &state, at));
        } else {
            let r = j.head("card", &id).ok_or_else(invalid)?;
            let c = &r.payload;
            if r.deleted
                || c["sourceID"] != sid
                || c["id"] != id
                || c["variantKey"] != name
                || c["templateID"] != tid
                || c["variantData"] != json!({"mode":"static"})
            {
                return Err(invalid());
            }
            j.checked_state(&id)?;
            match c["generationStatus"].as_str() {
                Some("deleted") if enabled => {
                    return Err(Error::Invalid("已移除的方向不能通过编辑重新启用"));
                }
                Some("deleted") => continue,
                Some("active" | "disabledByTemplate") => {}
                _ => return Err(invalid()),
            }
            if c["generationStatus"] != status {
                let mut next = c.clone();
                next["generationStatus"] = json!(status);
                next["updatedAt"] = json!(at);
                changes.push(entity(op, "card", &id, Some(&r.revision), &next, at));
            }
            touched.push(id);
        }
    }
    Ok(touched)
}

impl Store {
    /// Explicitly assign stable paragraph IDs to a local Markdown note.
    /// Merely browsing cards should never mutate a draft or activate a journal.
    pub fn prepare_card_source(&self, id: i64, revision: i64, book: i64) -> Result<i64> {
        let tx = rusqlite::Transaction::new_unchecked(
            &self.0,
            rusqlite::TransactionBehavior::Immediate,
        )?;
        let n = self.get(id)?;
        if n.book != book || n.revision != revision || n.trash {
            return Err(Error::Conflict);
        }
        if !self.journal(book)?.writable() {
            return Err(Error::Invalid("当前闪卡库不可写"));
        }
        if n.structured {
            return Ok(revision);
        }
        if n.body.trim().is_empty() {
            return Err(Error::Invalid("请先输入制卡所需的段落"));
        }
        let doc = self.read_document(id, revision, false)?;
        let next = self.write_revision(
            id,
            revision,
            crate::Draft {
                title: n.title,
                body: n.body,
            },
            Some(doc.to_string()),
        )?;
        tx.commit()?;
        Ok(next)
    }

    pub fn card_blocks(&self, book: i64, note: i64) -> Result<Vec<CardBlock>> {
        // Resolve duplicate IDs across the entire workspace, including trash.
        let (revision,raw):(i64,String)=self.0.query_row(
            "SELECT revision, structure FROM notes WHERE id=? AND book=? AND trash=0 AND structure IS NOT NULL",
            params![note,book],|r|Ok((r.get(0)?,r.get(1)?))).optional()?.ok_or(Error::Invalid("请选择本笔记本的结构化文档"))?;
        crate::unique_json::check(&raw)?;
        let doc: Value =
            serde_json::from_str(raw.trim_start_matches('\u{feff}')).map_err(|_| invalid())?;
        let mut stmt=self.0.prepare("SELECT s.block FROM source_blocks s WHERE s.note=?1 AND NOT EXISTS(
            SELECT 1 FROM source_blocks x JOIN notes n ON n.id=x.note JOIN books b ON b.id=n.book
            WHERE x.block=s.block AND x.note<>?1 AND b.workspace=(SELECT workspace FROM books WHERE id=?2))")?;
        let unique = stmt
            .query_map(params![note, book], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<BTreeSet<_>>>()?;
        let mut seen = BTreeSet::new();
        let mut duplicate = BTreeSet::new();
        let mut result = vec![];
        let mut stack = vec![&doc];
        while let Some(node) = stack.pop() {
            if let Some(children) = node["Children"].as_array() {
                stack.extend(children.iter().rev());
            }
            let Some(id) = node["ID"].as_str() else {
                continue;
            };
            if !seen.insert(id) {
                duplicate.insert(id);
                continue;
            }
            if !unique.contains(id)
                || !plain(node)
                || id.len() != 22
                || !id.as_bytes()[..14].iter().all(u8::is_ascii_digit)
                || id.as_bytes()[14] != b'-'
                || !id.as_bytes()[15..].iter().all(u8::is_ascii_alphanumeric)
            {
                continue;
            }
            let mut value = String::new();
            text(node, &mut value);
            if !value.trim().is_empty() {
                result.push(CardBlock::new(note, revision, id, value.trim_end()));
            }
        }
        result.retain(|item| !duplicate.contains(item.pick.block.as_str()));
        Ok(result)
    }

    pub fn save_qa(&self, edit: QaEdit) -> Result<String> {
        if !(2..=65).contains(&edit.blocks.len()) {
            return Err(Error::Invalid("请选择一个问题和 1 至 64 个答案块"));
        }
        let tx = self.0.unchecked_transaction()?;
        let book = edit.book;
        let j = self.journal(book)?;
        j.can_manage()?;
        if edit.stamp != j.stamp(book) {
            return Err(Error::Conflict);
        }
        let at = review::now(&tx)?;
        let mut blocks = BTreeSet::new();
        let mut grouped = BTreeMap::new();
        for pick in &edit.blocks {
            if !blocks.insert(&pick.block) {
                return Err(Error::Invalid("问题和答案不能使用重复的块"));
            }
            grouped.entry(pick.note).or_insert_with(Vec::new).push(pick);
        }
        for (note, picks) in grouped {
            let valid = self.card_blocks(book, note)?;
            if picks.iter().any(|p| !valid.iter().any(|b| b.pick == **p)) {
                return Err(Error::Conflict);
            }
        }
        let mut ops = Vec::new();
        if let Some(setup) = ensure_basic(&j)? {
            ops.push(setup)
        }
        let (sid, mut source, parent) = if let Some(target) = &edit.existing {
            let card = self.check_target(book, &j, target, at)?;
            if card.prompt.is_none() {
                return Err(invalid());
            }
            let sid = j.get("card", &card.id).ok_or_else(invalid)?["sourceID"]
                .as_str()
                .ok_or_else(invalid)?;
            let current = j.head("cardSource", sid).ok_or_else(invalid)?;
            if !current.payload["disabledTemplateIDs"].is_null()
                && current.payload["disabledTemplateIDs"]
                    .as_array()
                    .is_none_or(|ids| {
                        ids.len() > 1 || ids.iter().any(|v| v != FORWARD && v != REVERSE)
                    })
            {
                return Err(Error::Invalid("当前模板配置无法安全修改"));
            }
            let candidates = variants(sid);
            if j.entries.iter().any(|((kind, id), heads)| {
                kind == "card"
                    && !candidates.iter().any(|v| &v.3 == id)
                    && heads
                        .values()
                        .any(|r| !r.deleted && r.payload["sourceID"] == sid)
            }) {
                return Err(invalid());
            }
            (
                sid.to_owned(),
                current.payload.clone(),
                Some(current.revision.as_str()),
            )
        } else {
            let sid = Uuid::new_v4().to_string();
            let source = json!({"id":sid,"schemaID":SCHEMA,"sourceType":"qa","generationConfig":{"type":"basic"},"status":"active"});
            (sid, source, None)
        };
        let op = Uuid::new_v4().to_string();
        let mut changes = vec![];
        source["primaryRefID"] = json!(update_refs(&j, &sid, &edit, &op, at, &mut changes)?);
        source
            .as_object_mut()
            .ok_or_else(invalid)?
            .remove("disabledTemplateIDs");
        match edit.direction {
            Direction::Forward => source["disabledTemplateIDs"] = json!([REVERSE]),
            Direction::Reverse => source["disabledTemplateIDs"] = json!([FORWARD]),
            Direction::Bidirectional => {}
        }
        if changes.is_empty() && j.get("cardSource", &sid) == Some(&source) {
            return Err(Error::Invalid("问答卡没有变化"));
        }
        // The source revision must be in the same batch as all changed
        // references, even when only the order of answer blocks changes.
        changes.push(entity(&op, "cardSource", &sid, parent, &source, at));
        let ids = update_cards(&j, &sid, &edit, &op, at, &mut changes)?;
        j.end_local_sessions(&ids, &mut ops, at)?;
        ops.push((op, Value::Array(changes)));
        let (path, bytes) = seal(ops, at, j.next_writer()?);
        self.append_cards(book, &j, at, &path, &bytes)?;
        tx.commit()?;
        Ok(sid)
    }
}
