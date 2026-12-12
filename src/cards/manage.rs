use super::{
    Card, Journal, Revision, Store, invalid, review, seal,
    session::{Day, entity},
    stable_id,
};
use crate::{Error, Result};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use uuid::Uuid;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Target {
    pub card: String,
    pub ticket: String,
}

#[derive(Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Management {
    Suspend,
    Resume,
    Remove,
    Bury,
    Unbury,
}

impl Journal {
    pub(super) fn can_manage(&self) -> Result<()> {
        if !self.writable() {
            return Err(Error::Invalid("当前闪卡库不可写"));
        }
        if self.entries.values().any(|heads| heads.len() != 1) {
            return Err(Error::Invalid(
                "闪卡库存在未解决的修订冲突，请先在思源中处理",
            ));
        }
        Ok(())
    }
    pub(super) fn checked_state(&self, id: &str) -> Result<&Revision> {
        let r = self.head("reviewState", id).ok_or_else(invalid)?;
        if r.deleted
            || r.payload["stateRevisionID"] != r.revision
            || r.payload["cardID"] != id
            || !review::supported(&r.payload)
        {
            return Err(invalid());
        }
        Ok(r)
    }

    // Pending foreign queues cannot be rewritten without their original scope,
    // order and repeat rules. A reviewed card that has graduated is no longer
    // pending. Only our own explicit one-card sessions can be abandoned here.
    pub(super) fn pending_sessions(&self) -> BTreeMap<String, Option<String>> {
        self.pending_except(None)
    }
    pub(super) fn pending_except(&self, ignore: Option<&str>) -> BTreeMap<String, Option<String>> {
        let mut pending = BTreeMap::new();
        for ((kind, _), heads) in &self.entries {
            if kind != "sessionCard" {
                continue;
            }
            for entry in heads.values().filter(|r| !r.deleted) {
                let sc = &entry.payload;
                let Some(id) = sc["cardID"].as_str() else {
                    continue;
                };
                let sid = sc["sessionID"].as_str().unwrap_or_default();
                let local_round = sid.starts_with(super::round::PREFIX);
                if Some(sid) == ignore || (!local_round && sc["status"] == "skipped") {
                    continue;
                }
                let Some(session) = self.head("studySession", sid) else {
                    pending.insert(id.to_owned(), None);
                    continue;
                };
                let s = &session.payload;
                if session.deleted || s["status"] == "completed" || s["status"] == "abandoned" {
                    continue;
                }
                if local_round {
                    pending.insert(id.to_owned(), None);
                    continue;
                }
                if sc["status"] == "reviewed"
                    && s["reviewMode"] == "normal"
                    && self.head("reviewState", id).is_some_and(|r| {
                        entry.batch != r.batch
                            || !matches!(
                                r.payload["state"].as_str(),
                                Some("learning" | "relearning")
                            )
                    })
                {
                    continue;
                }
                let day = Day {
                    start: s["reviewDayStart"].as_i64().unwrap_or_default(),
                    end: s["reviewDayEnd"].as_i64().unwrap_or_default(),
                };
                let local = self
                    .session(id, day)
                    .is_some_and(|(active, _)| active.id == sid);
                pending
                    .entry(id.to_owned())
                    .and_modify(|v| *v = None)
                    .or_insert_with(|| local.then(|| sid.to_owned()));
            }
        }
        pending
    }

    pub(super) fn held(&self, id: &str) -> bool {
        self.pending.get(id).is_some_and(Option::is_none)
    }

    pub(super) fn end_local_sessions(
        &self,
        ids: &[String],
        ops: &mut Vec<(String, Value)>,
        at: i64,
    ) -> Result<()> {
        for id in ids {
            let Some(active) = self.pending.get(id) else {
                continue;
            };
            let sid = active.as_deref().ok_or(Error::Invalid(
                "此卡正在其他复习会话中，请先在思源中结束该会话",
            ))?;
            let session = self.head("studySession", sid).ok_or_else(invalid)?;
            let s = &session.payload;
            let op = Uuid::new_v4().to_string();
            let mut end = s.clone();
            end["status"] = json!("abandoned");
            end["endedAt"] = json!(at);
            let finish = entity(&op, "studySession", sid, Some(&session.revision), &end, at);
            ops.push((op, json!([finish])));
        }
        Ok(())
    }
}

impl Store {
    pub(super) fn check_target(
        &self,
        book: i64,
        j: &Journal,
        target: &Target,
        at: i64,
    ) -> Result<Card> {
        let current = self
            .card_list(book, j, Some(&target.card), at)?
            .cards
            .into_iter()
            .next()
            .ok_or(Error::Conflict)?;
        if current.ticket != target.ticket || current.id != target.card {
            return Err(Error::Conflict);
        }
        Ok(current)
    }

    pub fn manage_card(&self, book: i64, target: Target, action: Management) -> Result<()> {
        let tx = self.0.unchecked_transaction()?;
        let j = self.journal(book)?;
        j.can_manage()?;
        let at = review::now(&tx)?;
        let current = self.check_target(book, &j, &target, at)?;
        let id = &current.id;
        let state = j.checked_state(id)?;
        let mut ops = vec![];
        j.end_local_sessions(std::slice::from_ref(id), &mut ops, at)?;
        let op = Uuid::new_v4().to_string();
        let mut payload = json!({"cardID":id,"changedAt":at,"input":{}});
        let change = if action == Management::Remove {
            let card = j.head("card", id).ok_or_else(invalid)?;
            let mut updated = card.payload.clone();
            updated["generationStatus"] = json!("deleted");
            updated["updatedAt"] = json!(at);
            payload["action"] = json!("remove");
            payload["beforeCard"] = card.payload.clone();
            payload["afterCard"] = updated.clone();
            entity(&op, "card", id, Some(&card.revision), &updated, at)
        } else {
            let mut before = state.payload.clone();
            before.as_object_mut().ok_or_else(invalid)?.remove("cardID");
            let mut after = before.clone();
            let name = match action {
                Management::Suspend if !current.suspended => {
                    after["suspended"] = json!(true);
                    "suspend"
                }
                Management::Resume if current.suspended => {
                    after["suspended"] = json!(false);
                    "resume"
                }
                Management::Bury if current.buried_until <= at => {
                    let until = Day::new(&tx, at)?.end;
                    after["buriedUntil"] = json!(until);
                    after["buriedReason"] = json!("manual");
                    payload["input"] = json!({"buriedUntil":until,"reason":"manual"});
                    "bury"
                }
                Management::Unbury if current.buried_until > at => {
                    let obj = after.as_object_mut().ok_or_else(invalid)?;
                    obj.remove("buriedUntil");
                    obj.remove("buriedReason");
                    "unbury"
                }
                _ => return Err(Error::Conflict),
            };
            after["stateRevisionID"] =
                json!(stable_id(&["entity-revision", &op, "reviewState", id]));
            payload["action"] = json!(name);
            payload["beforeState"] = before;
            payload["afterState"] = after.clone();
            after["cardID"] = json!(id);
            entity(&op, "reviewState", id, Some(&state.revision), &after, at)
        };
        let event = json!({"kind":"event","event":{"eventType":"cardStateChanged",
            "eventID":stable_id(&["card-management-event",&op,id]),"entityID":id,"occurredAt":at,"payload":payload}});
        ops.push((op, json!([change, event])));
        let (path, bytes) = seal(ops, at, j.next_writer()?);
        self.append_cards(book, &j, at, &path, &bytes)?;
        tx.commit()?;
        Ok(())
    }
}
