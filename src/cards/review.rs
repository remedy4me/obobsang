use super::session::{Day, Review};
use super::{Card, Journal, Revision, fsrs, invalid, seal, stable_id};
use crate::{Error, Result, Store};
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

pub(super) fn now(db: &Connection) -> Result<i64> {
    Ok(db.query_row(
        "SELECT CAST(unixepoch('subsec')*1000 AS INTEGER)",
        [],
        |r| r.get(0),
    )?)
}

struct Usage {
    card: String,
    preset: String,
    new: bool,
    session: Option<(String, String, u64)>,
}
#[derive(Default)]
pub(super) struct History {
    presets: BTreeMap<String, String>,
    ratings: BTreeMap<(i64, String), Usage>,
    undone: BTreeSet<String>,
}

impl History {
    pub(super) fn preset(&mut self, revision: &str, id: &str) {
        self.presets.insert(revision.into(), id.into());
    }
    pub(super) fn event(&mut self, event: &Value) {
        let data = &event["payload"];
        if event["eventType"] == "reviewUndone" {
            if let Some(id) = data["reviewEventID"].as_str() {
                self.undone.insert(id.into());
            }
        } else if event["eventType"] == "review"
            && data["kind"] == "review"
            && data["reviewMode"] == "normal"
            && let (Some(at), Some(event_id), Some(card), Some(revision), Some(state)) = (
                data["reviewedAt"].as_i64(),
                event["eventID"].as_str(),
                data["cardID"].as_str(),
                data["presetRevisionID"].as_str(),
                data["beforeState"]["state"].as_str(),
            )
        {
            self.ratings.insert(
                (at, event_id.into()),
                Usage {
                    card: card.into(),
                    preset: revision.into(),
                    new: state == "new",
                    session: data["sessionID"]
                        .as_str()
                        .filter(|id| id.starts_with(super::round::PREFIX))
                        .map(|id| {
                            (
                                id.into(),
                                data["rating"].as_str().unwrap_or_default().into(),
                                data["durationMS"].as_u64().unwrap_or_default(),
                            )
                        }),
                },
            );
        }
    }

    pub(super) fn stats(&self, sid: &str) -> ([u64; 4], u64) {
        let mut scores = [0; 4];
        let mut duration = 0u64;
        for ((_, event), usage) in &self.ratings {
            let Some((session, rating, ms)) = &usage.session else {
                continue;
            };
            if session == sid
                && !self.undone.contains(event)
                && let Some(i) = ["again", "hard", "good", "easy"]
                    .iter()
                    .position(|r| *r == rating)
            {
                scores[i] += 1;
                duration = duration.saturating_add(*ms);
            }
        }
        (scores, duration)
    }

    // Count each card's first non-undone normal review on the local calendar day.
    pub(super) fn usage(&self, day: Day) -> Budget<'_> {
        let Day { start, end } = day;
        let mut budget = Budget::default();
        for ((_, event), usage) in self
            .ratings
            .range((start, String::new())..(end, String::new()))
        {
            // Legacy history without a linked preset doesn't consume a slot.
            let Some(preset) = self.presets.get(&usage.preset) else {
                continue;
            };
            if self.undone.contains(event) || !budget.seen.insert(&usage.card) {
                continue;
            }
            *budget.count.entry((preset, usage.new)).or_default() += 1;
        }
        budget
    }
    #[cfg(test)]
    fn budget(
        &self,
        db: &Connection,
        at: i64,
        preset: &Revision,
        id: &str,
        new: bool,
    ) -> Result<()> {
        self.usage(Day::new(db, at)?)
            .remaining(preset, id, new)
            .is_none_or(|n| n > 0)
            .then_some(())
            .ok_or_else(invalid)
    }
}

#[derive(Default)]
pub(super) struct Budget<'a> {
    seen: BTreeSet<&'a str>,
    count: BTreeMap<(&'a str, bool), u64>,
}
impl Budget<'_> {
    // Repeated steps for a card already studied today are exempt.
    pub fn remaining(&self, preset: &Revision, id: &str, new: bool) -> Option<u64> {
        if self.seen.contains(id) {
            return None;
        }
        let used = self
            .count
            .get(&(preset.id.as_str(), new))
            .copied()
            .unwrap_or_default();
        let limit = preset.payload[if new { "newLimit" } else { "reviewLimit" }]
            .as_u64()
            .unwrap_or(0);
        Some(limit.saturating_sub(used))
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StudyRating {
    pub book: i64,
    pub card: String,
    pub revision: String,
    pub ticket: String,
    pub rating: String,
    pub duration_ms: i64,
    pub learn_ahead: bool,
}
#[derive(Serialize)]
pub struct StudyResult {
    pub due: i64,
    pub buried: Vec<String>,
}

fn nonempty<'a>(obj: &'a Value, key: &str) -> Option<&'a str> {
    obj[key].as_str().filter(|v| !v.is_empty())
}

// Replacing a state must not discard fields from a newer, unsupported
// scheduler. Check both the graded card and every state to be buried.
pub(super) fn supported(state: &Value) -> bool {
    state.as_object().is_some_and(|map| {
        map.keys().all(|key| {
            matches!(
                key.as_str(),
                "cardID"
                    | "state"
                    | "due"
                    | "lastReview"
                    | "stability"
                    | "difficulty"
                    | "elapsedDays"
                    | "scheduledDays"
                    | "reps"
                    | "lapses"
                    | "suspended"
                    | "buriedUntil"
                    | "buriedReason"
                    | "stateRevisionID"
            )
        })
    }) && matches!(
        state["state"].as_str(),
        Some("new" | "learning" | "review" | "relearning")
    ) && ["elapsedDays", "scheduledDays", "reps", "lapses"]
        .iter()
        .all(|k| state[k].is_u64())
        && ["stability", "difficulty"]
            .iter()
            .all(|k| state[k].as_f64().is_some_and(|x| x >= 0.0))
        && state["due"].as_i64().is_some_and(|due| due >= 0)
        && state["suspended"].is_boolean()
        && state.get("buriedReason").is_none_or(Value::is_string)
        && ["buriedUntil", "lastReview"].iter().all(|k| {
            state
                .get(k)
                .is_none_or(|v| v.as_i64().is_some_and(|t| t >= 0))
        })
}

impl Journal {
    pub(super) fn ready(&self, id: &str, at: i64) -> bool {
        let Some(head) = self.head("reviewState", id) else {
            return false;
        };
        let state = &head.payload;
        self.writable()
            && !head.deleted
            && state["stateRevisionID"] == head.revision
            && state["cardID"] == id
            && state["suspended"] == false
            && supported(state)
            && state["buriedUntil"].as_i64().unwrap_or_default() <= at
            && state["lastReview"].as_i64().unwrap_or_default() <= at
    }

    // Precedence follows kernel/flashcard/source_preset.go and query_sql.go.
    pub(super) fn preset_for(
        &self,
        db: &Connection,
        note: i64,
        id: &str,
    ) -> Result<Option<&Revision>> {
        let card = self.get("card", id).ok_or_else(invalid)?;
        let source = self
            .get("cardSource", card["sourceID"].as_str().ok_or_else(invalid)?)
            .ok_or_else(invalid)?;
        if !card["editLater"].is_null() {
            return Ok(None);
        }
        let mut preset =
            nonempty(card, "presetOverrideID").or_else(|| nonempty(source, "presetOverrideID"));
        let mut priority =
            nonempty(card, "priorityOverride").or_else(|| nonempty(source, "priority"));
        let policies = || {
            self.entries
                .range(("studyPolicy".into(), String::new())..)
                .take_while(|((kind, _), _)| kind == "studyPolicy")
        };
        if policies().next().is_some() {
            let mut stmt=db.prepare("WITH RECURSIVE ancestors(id,parent,doc,depth) AS (
              SELECT id,parent,json_extract(ltrim(structure,char(65279)),'$.ID'),0 FROM notes WHERE id=?1
              UNION ALL SELECT n.id,n.parent,coalesce(n.source_id,json_extract(ltrim(n.structure,char(65279)),'$.ID')),a.depth+1
              FROM notes n JOIN ancestors a ON a.parent=n.id WHERE a.depth<128)
              SELECT 'document',doc,depth FROM ancestors WHERE doc IS NOT NULL
              UNION ALL SELECT 'notebook',b.source_path,130 FROM books b JOIN notes n ON n.book=b.id WHERE n.id=?1 ORDER BY 3")?;
            let mut rows = stmt.query([note])?;
            while let Some(row) = rows.next()? {
                let scope: String = row.get(0)?;
                let target: String = row.get(1)?;
                for (_, heads) in policies() {
                    for head in heads.values().filter(|r| !r.deleted) {
                        let policy = &head.payload;
                        if policy["scopeType"] == scope && policy["scopeID"] == target {
                            if heads.len() != 1 {
                                return Ok(None);
                            }
                            preset = preset.or_else(|| nonempty(policy, "defaultPresetID"));
                            priority = priority.or_else(|| nonempty(policy, "priority"));
                        }
                    }
                }
            }
        }
        if priority == Some("paused") {
            return Ok(None);
        }
        let preset = preset.unwrap_or("07123aba-14b9-5673-91d5-b08aeb1cad3f");
        Ok(self
            .head("schedulerPreset", preset)
            .filter(|r| !r.deleted && r.payload["schedulerVersion"] == fsrs::VERSION))
    }
}

impl Store {
    pub fn due_cards(&self, book: i64) -> Result<Vec<Card>> {
        let mut selected = BTreeMap::new();
        Ok(self
            .cards(book)?
            .cards
            .into_iter()
            .filter(|c| {
                if !c.eligible {
                    return false;
                }
                let Some((group, limit)) = &c.allowance else {
                    return true;
                };
                let count = selected.entry(group.clone()).or_insert(0u64);
                *count += 1;
                *count <= *limit
            })
            .collect())
    }

    pub fn review_card(
        &self,
        book: i64,
        card: &str,
        revision: &str,
        rating: &str,
        duration_ms: i64,
    ) -> Result<i64> {
        Ok(self
            .rate(
                StudyRating {
                    book,
                    card: card.into(),
                    revision: revision.into(),
                    ticket: String::new(),
                    rating: rating.into(),
                    duration_ms,
                    learn_ahead: false,
                },
                false,
            )?
            .due)
    }

    pub fn study_card(&self, review: StudyRating) -> Result<StudyResult> {
        self.rate(review, true)
    }
    fn rate(&self, request: StudyRating, study: bool) -> Result<StudyResult> {
        let tx = self.0.unchecked_transaction()?;
        let journal = self.journal(request.book)?;
        let result = self.rate_at(request, study, &journal, now(&tx)?, None)?;
        tx.commit()?;
        Ok(result)
    }
    pub(super) fn rate_at(
        &self,
        request: StudyRating,
        study: bool,
        journal: &Journal,
        at: i64,
        round: Option<&str>,
    ) -> Result<StudyResult> {
        let StudyRating {
            book,
            ref card,
            ref revision,
            ref rating,
            duration_ms,
            ref ticket,
            learn_ahead,
        } = request;
        let (card, revision, rating) = (card.as_str(), revision.as_str(), rating.as_str());
        if duration_ms < 0 {
            return Err(Error::Invalid("复习时长不能为负数"));
        }
        let day = Day::new(&self.0, at)?;
        let current = self
            .card_list(book, journal, Some(card), at)?
            .cards
            .into_iter()
            .find(|c| c.id == card)
            .ok_or(Error::Invalid("闪卡已不可用"))?;
        if current.revision != revision {
            return Err(Error::Invalid("闪卡排期已更新，请重新打开"));
        }
        if study && &current.ticket != ticket {
            return Err(Error::Invalid("闪卡来源、排期或复习日已更新，请重新打开"));
        }
        if current
            .allowance
            .as_ref()
            .is_some_and(|(_, left)| *left == 0)
        {
            return Err(Error::Invalid("已达到当前预设的每日复习上限"));
        }
        if learn_ahead {
            if !study || (!current.early && round.is_none()) {
                return Err(Error::Invalid("该卡片当前无法提前学习，请刷新复习队列"));
            }
        } else if !current.eligible {
            return Err(Error::Invalid("该卡片尚未到期、已暂停或不支持当前排期策略"));
        }

        let preset = journal
            .preset_for(&self.0, current.note, card)?
            .ok_or_else(invalid)?;

        let source = journal.get("card", card).ok_or_else(invalid)?["sourceID"]
            .as_str()
            .ok_or_else(invalid)?;
        let mut before = journal
            .get("reviewState", card)
            .ok_or_else(invalid)?
            .clone();
        before.as_object_mut().ok_or_else(invalid)?.remove("cardID");
        let op = Uuid::new_v4().to_string();
        let next = stable_id(&["entity-revision", &op, "reviewState", card]);
        let p = &preset.payload;
        let mut after = fsrs::schedule(&before, p, rating, at, &next)?;
        let threshold = p["leechThreshold"].as_u64().ok_or_else(invalid)?;
        let leech = rating == "again"
            && threshold > 0
            && after["lapses"].as_u64().ok_or_else(invalid)? >= threshold;
        if leech && matches!(p["leechAction"].as_str(), Some("suspend" | "tagAndSuspend")) {
            after["suspended"] = json!(true)
        }
        if !supported(&after) {
            return Err(invalid());
        }
        let due = after["due"].as_i64().ok_or_else(invalid)?;
        let mut state = after.clone();
        state["cardID"] = json!(card);
        let mut changes = vec![json!({"kind":"entityRevision","revision":{
            "entityID":card,"entityType":"reviewState","revisionID":next,"updatedAt":at,"deleted":false,
            "parentRevisionIDs":[revision],"payload":state
        }})];
        if leech && matches!(p["leechAction"].as_str(), Some("tag" | "tagAndSuspend")) {
            let tag = stable_id(&["builtin", "leech-tag"]);
            let assignment = stable_id(&["tag-assignment", &tag, "card", card]);
            for (kind, id, payload) in [
                (
                    "tag",
                    &tag,
                    json!({"id":tag,"name":"Leech","normalizedName":"leech"}),
                ),
                (
                    "tagAssignment",
                    &assignment,
                    json!({"id":assignment,"tagID":tag,"targetType":"card","targetID":card}),
                ),
            ] {
                if journal.get(kind, id).is_some() {
                    continue;
                }
                let mut change = json!({"kind":"entityRevision","revision":{"entityID":id,"entityType":kind,
                    "revisionID":stable_id(&["entity-revision",&op,kind,id]),"updatedAt":at,"deleted":false,"payload":payload}});
                if let Some(parent) = journal.head(kind, id) {
                    change["revision"]["parentRevisionIDs"] = json!([parent.revision])
                } else if journal.entries.contains_key(&(kind.into(), id.clone())) {
                    return Err(invalid());
                }
                changes.push(change);
            }
        }
        let review = Review {
            journal,
            op: &op,
            card: &current,
            at,
            day,
        };
        let buried = review.bury(source, p, &mut changes)?;
        let mut ops = vec![(op.clone(), Value::Null)];
        let session = if let Some(sid) = round {
            review.round_update(sid, &buried, &mut changes)?;
            Some(sid.to_owned())
        } else if study {
            review.session(&after, &mut changes, &mut ops)?
        } else {
            None
        };
        let mut input = json!({"rating":rating,"reviewedAt":at,"requestRetention":p["requestRetention"],
            "maximumInterval":p["maximumInterval"],"weights":p["weights"],"enableShortTerm":true,"enableFuzz":false,
            "leechThreshold":threshold,"leechAction":p["leechAction"]});
        input["buryUntil"] = json!(day.end);
        if learn_ahead {
            input["learnAhead"] = json!(true);
        }
        let mut event = json!({"kind":"event","event":{"entityID":card,"eventID":stable_id(&["review-event",&op,card]),
            "eventType":"review","occurredAt":at,"payload":{"cardID":card,"sourceID":source,"kind":"review",
            "rating":rating,"reviewedAt":at,"durationMS":duration_ms,"baseStateRevisionID":revision,"beforeState":before,
            "afterState":after,"schedulerVersion":fsrs::VERSION,"presetRevisionID":preset.revision,
            "schedulerInput":input,"reviewMode":"normal"}}});
        if let Some(sid) = session {
            event["event"]["payload"]["sessionID"] = json!(sid);
        }
        let undo = round
            .map(|sid| Self::before_rating(journal, &event, &changes).map(|data| (sid, data)))
            .transpose()?;
        changes.push(event);
        ops.iter_mut()
            .find(|(id, _)| id == &op)
            .ok_or_else(invalid)?
            .1 = Value::Array(changes);
        let (path, bytes) = seal(ops, at, journal.next_writer()?);
        if let Some((sid, data)) = undo {
            self.remember_rating(journal, sid, book, &bytes, &data)?;
        }
        self.0.execute(
            "INSERT INTO resources(workspace,path,data,edited)
                    SELECT workspace,?,x'',? FROM books WHERE id=?",
            params![path, bytes, book],
        )?;
        Ok(StudyResult { due, buried })
    }
}

#[test]
fn daily_limits_count_initial_reviews_and_honor_undo() {
    let db = Connection::open_in_memory().unwrap();
    let mut history = History::default();
    let at = now(&db).unwrap();
    let preset = Revision {
        batch: 0,
        id: "preset".into(),
        kind: "schedulerPreset".into(),
        revision: "r".into(),
        deleted: false,
        parents: vec![],
        payload: json!({"newLimit":1,"reviewLimit":1}),
    };
    history.preset("r", "preset");
    let review = |id: &str, state: &str| {
        json!({"eventType":"review","eventID":id,"payload":{
            "kind":"review","reviewMode":"normal","reviewedAt":at,"presetRevisionID":"r",
            "beforeState":{"state":state},"cardID":"c"
        }})
    };
    history.event(&review("1", "new"));
    history.event(&review("2", "learning"));
    assert!(history.budget(&db, at, &preset, "next", true).is_err());
    assert!(history.budget(&db, at, &preset, "next", false).is_ok());
    assert!(history.budget(&db, at, &preset, "c", true).is_ok());
    history.event(&json!({"eventType":"reviewUndone","payload":{"reviewEventID":"1"}}));
    assert!(history.budget(&db, at, &preset, "next", true).is_ok());
    assert!(history.budget(&db, at, &preset, "next", false).is_err());
}
