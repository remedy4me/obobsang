// Explicit, frozen queues. Only queues we created can be managed here.
// The native V2 journal is the sole source of progress, including repeats.
use super::{
    Card, Journal, ReviewSet, Revision, StudyRating, canonical_digest, digest, invalid, review,
    seal,
    session::{Day, Review, entity},
    stable_id,
};
use crate::{Error, Result, Store};
use rusqlite::{OptionalExtension, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

pub(super) const PREFIX: &str = "obobsang2-round-";
const MAX: usize = 200;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RoundScope {
    pub books: Vec<i64>,
    pub sets: Vec<String>,
    pub limit: usize,
}
#[derive(Serialize)]
pub struct RoundPlan {
    pub books: BTreeMap<i64, String>,
    pub sets: Vec<ReviewSet>,
    pub active: Vec<Active>,
    pub count: usize,
    pub new: usize,
    pub token: String,
}
#[derive(Serialize)]
pub struct Active {
    pub id: String,
    pub started: i64,
    pub total: usize,
    pub expired: bool,
}
#[derive(Serialize)]
pub struct RoundView {
    pub token: String,
    pub total: usize,
    pub finished: usize,
    pub skipped: usize,
    pub siblings: usize,
    pub repeats: usize,
    pub scores: [u64; 4],
    pub duration_ms: u64,
    pub expired: bool,
    pub blocked: usize,
    pub undo: bool,
    pub next: Option<Card>,
    pub notebook: Option<String>,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum RoundAction {
    Rate {
        card: String,
        rating: String,
        duration_ms: i64,
        learn_ahead: bool,
    },
    Skip {
        card: String,
    },
    Undo,
    Finish,
    Abandon,
}

fn same_day(s: &Value, day: Day) -> bool {
    s["reviewDayStart"] == day.start && s["reviewDayEnd"] == day.end
}
fn entry_id(sid: &str, id: &str) -> String {
    stable_id(&["session-card", sid, id])
}
fn repeat(entry: &Revision, state: &Revision) -> bool {
    entry.payload["status"] == "reviewed"
        && state.batch == entry.batch
        && matches!(
            state.payload["state"].as_str(),
            Some("learning" | "relearning")
        )
        && state.payload["due"].as_i64().is_some_and(|v| v > 0)
}
fn move_entry(entry: &Revision, op: &str, at: i64, reason: Option<&str>) -> Result<Value> {
    let mut p = entry.payload.clone();
    let obj = p.as_object_mut().ok_or_else(invalid)?;
    if let Some(reason) = reason {
        obj.insert("status".into(), json!("skipped"));
        obj.insert("skipReason".into(), json!(reason));
    } else {
        obj.insert("status".into(), json!("reviewed"));
        obj.remove("skipReason");
    }
    Ok(entity(
        op,
        "sessionCard",
        &entry.id,
        Some(&entry.revision),
        &p,
        at,
    ))
}
impl Review<'_> {
    pub(super) fn round_update(
        &self,
        sid: &str,
        buried: &[String],
        changes: &mut Vec<Value>,
    ) -> Result<()> {
        let entry = self
            .journal
            .head("sessionCard", &entry_id(sid, &self.card.id))
            .ok_or_else(invalid)?;
        changes.push(move_entry(entry, self.op, self.at, None)?);
        for id in buried {
            if self.journal.pending.contains_key(id) {
                return Err(Error::Invalid("同源卡正在其他学习会话中，未保存评分"));
            }
            if let Some(other) = self.journal.head("sessionCard", &entry_id(sid, id))
                && !other.deleted
                && (matches!(other.payload["status"].as_str(), Some("queued" | "shown"))
                    || repeat(other, self.journal.checked_state(id)?))
            {
                changes.push(move_entry(other, self.op, self.at, Some("siblingBuried"))?);
            }
        }
        Ok(())
    }
}

impl Journal {
    // A session ID prefix alone is not an authorization to loosen locks.
    fn round_ids<'a>(&'a self, sid: &str) -> Result<Vec<&'a str>> {
        let s = self.get("studySession", sid).ok_or(Error::Conflict)?;
        let ids = s["cardIDs"].as_array().ok_or_else(invalid)?;
        let started = s["startedAt"].as_i64().ok_or_else(invalid)?;
        let start = s["reviewDayStart"].as_i64().ok_or_else(invalid)?;
        let end = s["reviewDayEnd"].as_i64().ok_or_else(invalid)?;
        if !sid
            .strip_prefix(PREFIX)
            .is_some_and(|tail| Uuid::parse_str(tail).is_ok_and(|u| u.to_string() == tail))
            || s["id"] != sid
            || s["seed"] != sid
            || s["status"] != "active"
            || s["reviewMode"] != "normal"
            || !s["endedAt"].is_null()
            || s["includeSuspended"] != false
            || s["includeBuried"] != false
            || s["includePaused"] != false
            || !s["reviewSetID"].is_null()
            || !s["reviewSetIDs"].is_null()
            || !s["queryAST"].is_null()
            || !(start..end).contains(&started)
            || !(1..=MAX).contains(&ids.len())
            || s["selectionDigest"] != digest(&s["cardIDs"].to_string())
        {
            return Err(invalid());
        }
        let mut seen = BTreeSet::new();
        let mut order = Vec::new();
        for (i, v) in ids.iter().enumerate() {
            let id = v
                .as_str()
                .filter(|id| !id.is_empty() && seen.insert(*id))
                .ok_or_else(invalid)?;
            let scid = entry_id(sid, id);
            let sc = self.get("sessionCard", &scid).ok_or_else(invalid)?;
            if sc["id"] != scid
                || sc["sessionID"] != sid
                || sc["cardID"] != id
                || sc["sort"] != i
                || !matches!(
                    sc["status"].as_str(),
                    Some("queued" | "shown" | "skipped" | "reviewed")
                )
                || !sc["stateRevisionID"]
                    .as_str()
                    .is_some_and(|s| !s.is_empty())
            {
                return Err(invalid());
            }
            order.push(id);
        }
        let count = self
            .entries
            .iter()
            .filter(|((kind, _), heads)| {
                kind == "sessionCard"
                    && heads
                        .values()
                        .any(|r| !r.deleted && r.payload["sessionID"] == sid)
            })
            .count();
        if count != ids.len() {
            return Err(invalid());
        }
        Ok(order)
    }
}

impl Store {
    fn round_books(&self, book: i64) -> Result<BTreeMap<i64, String>> {
        let mut q = self.0.prepare(
            "SELECT id,name FROM books WHERE workspace=(SELECT workspace FROM books WHERE id=?)",
        )?;
        let books = q
            .query_map([book], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<BTreeMap<_, _>>>()?;
        if !books.contains_key(&book) {
            return Err(Error::Invalid("请先打开已导入工作空间中的笔记本"));
        }
        Ok(books)
    }
    pub fn round_plan(&self, book: i64, scope: &RoundScope) -> Result<RoundPlan> {
        let tx = self.0.unchecked_transaction()?;
        let j = self.journal(book)?;
        let (plan, _) = self.plan_at(book, scope, &j, review::now(&tx)?)?;
        tx.commit()?;
        Ok(plan)
    }
    fn plan_at(
        &self,
        book: i64,
        scope: &RoundScope,
        j: &Journal,
        at: i64,
    ) -> Result<(RoundPlan, Vec<Card>)> {
        j.can_manage()?;
        let day = Day::new(&self.0, at)?;
        let books = self.round_books(book)?;
        let chosen: BTreeSet<_> = scope.books.iter().copied().collect();
        let sets: BTreeSet<_> = scope.sets.iter().collect();
        if !(1..=MAX).contains(&scope.limit)
            || chosen.is_empty()
            || chosen.len() != scope.books.len()
            || !chosen.iter().all(|id| books.contains_key(id))
            || sets.len() != scope.sets.len()
        {
            return Err(Error::Invalid(
                "请选择同一工作空间的已打开笔记本和 1 至 200 张卡",
            ));
        }
        // Do not split a sibling group between two active queues. Otherwise
        // grading either side could require changing the other queue's state.
        let source = |id: &str| j.get("card", id)?.get("sourceID")?.as_str();
        let held_sources: BTreeSet<_> = j.pending.keys().filter_map(|id| source(id)).collect();
        let mut list = self.card_catalog(book, j, at, Some(&chosen), |id| {
            !j.pending.contains_key(id) && source(id).is_some_and(|s| !held_sources.contains(s))
        })?;
        // Manual includes only. Never evaluate or misrepresent a dynamic query.
        list.sets.retain(|set| {
            j.get("reviewSet", &set.id)
                .is_some_and(|s| s["queryAST"].is_null() && s["id"] == set.id)
        });
        if !sets.iter().all(|id| list.sets.iter().any(|s| s.id == **id)) {
            return Err(Error::Invalid("牌组已变化或包含暂不支持的动态规则"));
        }
        let mut used = BTreeMap::new();
        let cards: Vec<_> = list
            .cards
            .into_iter()
            .filter(|c| {
                if !c.eligible || (!sets.is_empty() && !c.sets.iter().any(|id| sets.contains(id))) {
                    return false;
                }
                if let Some((key, left)) = &c.allowance {
                    let count = used.entry(key.clone()).or_insert(0u64);
                    *count += 1;
                    return *count <= *left;
                }
                true
            })
            .take(scope.limit)
            .collect();
        let mut active = vec![];
        for (kind, id) in j.entries.keys() {
            if kind == "studySession"
                && id.starts_with(PREFIX)
                && let Some(s) = j.get(kind, id)
                && s["status"] == "active"
            {
                active.push(Active {
                    id: id.clone(),
                    started: s["startedAt"].as_i64().unwrap_or_default(),
                    total: s["cardIDs"].as_array().map_or(0, Vec::len),
                    expired: !same_day(s, day),
                });
            }
        }
        active.sort_by_key(|s| std::cmp::Reverse(s.started));
        let token = canonical_digest(json!([
            j.stamp(book),
            day.start,
            day.end,
            scope,
            cards.iter().map(|c| &c.ticket).collect::<Vec<_>>()
        ]));
        Ok((
            RoundPlan {
                books,
                sets: list.sets,
                active,
                count: cards.len(),
                new: cards.iter().filter(|c| c.state == "new").count(),
                token,
            },
            cards,
        ))
    }
    pub fn start_round(&self, book: i64, scope: &RoundScope, token: &str) -> Result<String> {
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        let j = self.journal(book)?;
        let at = review::now(&tx)?;
        let day = Day::new(&tx, at)?;
        let (plan, cards) = self.plan_at(book, scope, &j, at)?;
        if token != plan.token {
            return Err(Error::Conflict);
        }
        if cards.is_empty() {
            return Err(Error::Invalid("当前范围没有可学习的到期卡"));
        }
        let sid = format!("{PREFIX}{}", Uuid::new_v4());
        let op = Uuid::new_v4().to_string();
        let ids = json!(cards.iter().map(|c| &c.id).collect::<Vec<_>>());
        let s = json!({"id":sid,"cardIDs":ids,"reviewMode":"normal","status":"active","seed":sid,
            "newLimit":scope.limit,"reviewLimit":scope.limit,"includeSuspended":false,"includeBuried":false,"includePaused":false,
            "selectionDigest":digest(&ids.to_string()),"startedAt":at,
            "reviewDayStart":day.start,"reviewDayEnd":day.end});
        let mut changes = vec![entity(&op, "studySession", &sid, None, &s, at)];
        for (i, c) in cards.iter().enumerate() {
            let scid = entry_id(&sid, &c.id);
            let p = json!({"id":scid,"sessionID":sid,"cardID":c.id,"stateRevisionID":c.revision,"sort":i,"status":"queued"});
            changes.push(entity(&op, "sessionCard", &scid, None, &p, at));
        }
        let (path, bytes) = seal(vec![(op, Value::Array(changes))], at, j.next_writer()?);
        self.append_cards(book, &j, at, &path, &bytes)?;
        tx.commit()?;
        Ok(sid)
    }
    pub fn study_round(&self, book: i64, sid: &str) -> Result<RoundView> {
        let tx = self.0.unchecked_transaction()?;
        let mut j = self.journal(book)?;
        let view = self.view_at(book, sid, &mut j, review::now(&tx)?)?;
        tx.commit()?;
        Ok(view)
    }
    fn view_at(&self, book: i64, sid: &str, j: &mut Journal, at: i64) -> Result<RoundView> {
        j.can_manage()?;
        let day = Day::new(&self.0, at)?;
        let books = self.round_books(book)?;
        j.pending = j.pending_except(Some(sid));
        let ids = j.round_ids(sid)?;
        let selected: BTreeSet<_> = ids.iter().copied().collect();
        let s = j.get("studySession", sid).ok_or(Error::Conflict)?;
        let started = s["startedAt"].as_i64().ok_or_else(invalid)?;
        let expired = !same_day(s, day) || started > at;
        let (scores, duration_ms) = j.history.stats(sid);
        let mut view = RoundView {
            token: String::new(),
            total: ids.len(),
            finished: 0,
            skipped: 0,
            siblings: 0,
            repeats: 0,
            scores,
            duration_ms,
            expired,
            blocked: 0,
            undo: false,
            next: None,
            notebook: None,
        };
        let mut cards: BTreeMap<_, _> = self
            .card_catalog(book, j, at, Some(&books.keys().copied().collect()), |id| {
                selected.contains(id)
            })?
            .cards
            .into_iter()
            .map(|c| (c.id.clone(), c))
            .collect();
        let tickets: Vec<_> = cards.values().map(|c| c.ticket.clone()).collect();
        for id in ids {
            let sc = j
                .head("sessionCard", &entry_id(sid, id))
                .ok_or_else(invalid)?;
            // Even a finished or skipped card may be affected by undo.
            // A missing or closed source blocks the entire round.
            let Some(mut c) = cards.remove(id) else {
                view.blocked += 1;
                continue;
            };
            if j.pending.contains_key(id) {
                view.blocked += 1;
                continue;
            }
            if sc.payload["status"] == "skipped" {
                view.skipped += 1;
                view.siblings += usize::from(sc.payload["skipReason"] == "siblingBuried");
                continue;
            }
            let Ok(state) = j.checked_state(id) else {
                view.blocked += 1;
                continue;
            };
            let reviewed = sc.payload["status"] == "reviewed";
            if reviewed
                && (!repeat(sc, state)
                    || state.payload["suspended"] == true
                    || state.payload["due"]
                        .as_i64()
                        .is_none_or(|due| due >= s["reviewDayEnd"].as_i64().unwrap_or_default()))
            {
                view.finished += 1;
                continue;
            }
            if expired {
                continue;
            }
            if reviewed {
                view.repeats += 1;
                c.early = c.due > at
                    && j.ready(id, at)
                    && j.preset_for(&self.0, c.note, id)?.is_some()
                    && c.allowance.as_ref().is_none_or(|(_, n)| *n > 0);
            }
            if (!reviewed && sc.payload["stateRevisionID"] != c.revision)
                || (reviewed
                    && state.payload["lastReview"]
                        .as_i64()
                        .is_none_or(|last| last < started))
                || (!c.eligible && !c.early)
            {
                view.blocked += 1;
                continue;
            }
            // Keep frozen order among due cards. Only offer the earliest
            // future learning step when every due card has been presented.
            if view
                .next
                .as_ref()
                .is_none_or(|prev| prev.early && (!c.early || c.due < prev.due))
            {
                view.next = Some(c);
            }
        }
        if view.blocked > 0 {
            view.next = None;
        }
        view.notebook = view.next.as_ref().and_then(|c| books.get(&c.book).cloned());
        view.undo = !expired && view.blocked == 0 && self.undo_record(book, sid, j)?.is_some();
        view.token = canonical_digest(json!([
            book,
            sid,
            j.stamp(book),
            day.start,
            day.end,
            expired,
            view.blocked,
            view.undo,
            tickets,
            view.next.as_ref().map(|c| (&c.id, c.early))
        ]));
        Ok(view)
    }
    pub fn round_action(
        &self,
        book: i64,
        sid: &str,
        token: &str,
        action: RoundAction,
    ) -> Result<()> {
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        let mut j = self.journal(book)?;
        let at = review::now(&tx)?;
        let view = self.view_at(book, sid, &mut j, at)?;
        if view.token != token {
            return Err(Error::Conflict);
        }
        if (view.expired || view.blocked > 0) && !matches!(action, RoundAction::Abandon) {
            return Err(Error::Invalid("学习日已改变，或卡片不可用，请重新检查会话"));
        }
        let op = Uuid::new_v4().to_string();
        let changes = match action {
            RoundAction::Rate {
                card,
                rating,
                duration_ms,
                learn_ahead,
            } => {
                let c = view
                    .next
                    .filter(|c| c.id == card && c.early == learn_ahead)
                    .ok_or(Error::Conflict)?;
                if !(0..=86400000).contains(&duration_ms) {
                    return Err(Error::Invalid("复习时长超出范围"));
                }
                self.rate_at(
                    StudyRating {
                        book: c.book,
                        card,
                        revision: c.revision,
                        ticket: c.ticket,
                        rating,
                        duration_ms,
                        learn_ahead,
                    },
                    true,
                    &j,
                    at,
                    Some(sid),
                )?;
                tx.commit()?;
                return Ok(());
            }
            RoundAction::Skip { card } => {
                if !view.next.is_some_and(|c| c.id == card) {
                    return Err(Error::Conflict);
                }
                let sc = j
                    .head("sessionCard", &entry_id(sid, &card))
                    .ok_or_else(invalid)?;
                vec![move_entry(sc, &op, at, Some("manual"))?]
            }
            RoundAction::Undo if view.undo => self.undo_changes(book, sid, &j, &op, at)?,
            RoundAction::Undo => return Err(Error::Conflict),
            RoundAction::Finish | RoundAction::Abandon => {
                let finish = matches!(action, RoundAction::Finish);
                if finish && view.total != view.finished + view.skipped {
                    return Err(Error::Invalid("还有未完成的卡片"));
                }
                let s = j.head("studySession", sid).ok_or_else(invalid)?;
                if s.payload["startedAt"].as_i64().is_none_or(|t| t > at) {
                    return Err(Error::Invalid("系统时间早于学习开始时间，请检查时钟"));
                }
                let mut end = s.payload.clone();
                end["status"] = json!(if finish { "completed" } else { "abandoned" });
                end["endedAt"] = json!(at);
                vec![entity(
                    &op,
                    "studySession",
                    sid,
                    Some(&s.revision),
                    &end,
                    at,
                )]
            }
        };
        let (path, bytes) = seal(vec![(op, Value::Array(changes))], at, j.next_writer()?);
        self.append_cards(book, &j, at, &path, &bytes)?;
        tx.commit()?;
        Ok(())
    }

    // Only allow undo of this connection's last local rating. The before
    // images and expected append digest live in TEMP, never in exported data.
    pub(super) fn before_rating(j: &Journal, event: &Value, changes: &[Value]) -> Result<Value> {
        let mut originals = vec![];
        for change in changes {
            let r = &change["revision"];
            let kind = r["entityType"].as_str().ok_or_else(invalid)?;
            if kind == "tag" {
                continue;
            }
            let id = r["entityID"].as_str().ok_or_else(invalid)?;
            let previous = j.get(kind, id);
            if !matches!(kind, "reviewState" | "sessionCard" | "tagAssignment")
                || (previous.is_none() && kind != "tagAssignment")
            {
                return Err(invalid());
            }
            originals.push(json!([kind, id, r["revisionID"], previous]));
        }
        let data = json!({"card":event["event"]["entityID"],"event":event["event"]["eventID"],"records":originals});
        Ok(data)
    }
    pub(super) fn remember_rating(
        &self,
        j: &Journal,
        sid: &str,
        book: i64,
        bytes: &[u8],
        data: &Value,
    ) -> Result<()> {
        // next_writer sorts strictly last, just as journal() replays it.
        let segment: super::Segment = serde_json::from_slice(bytes).map_err(|_| invalid())?;
        let mut snapshot = j.snapshot.clone();
        use sha2::Digest;
        snapshot.update(segment.checksum.as_bytes());
        let expected = j.stamp_with(0, snapshot);
        self.0.execute_batch("CREATE TEMP TABLE IF NOT EXISTS round_undo(workspace INTEGER PRIMARY KEY, sid TEXT, stamp TEXT, data TEXT)")?;
        self.0.execute(
            "INSERT OR REPLACE INTO temp.round_undo SELECT workspace,?,?,? FROM books WHERE id=?",
            params![sid, expected, data.to_string(), book],
        )?;
        Ok(())
    }
    fn undo_record(&self, book: i64, sid: &str, j: &Journal) -> Result<Option<String>> {
        if !self.0.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_temp_master WHERE name='round_undo')",
            [],
            |r| r.get::<_, bool>(0),
        )? {
            return Ok(None);
        }
        Ok(self.0.query_row("SELECT data FROM temp.round_undo WHERE workspace=(SELECT workspace FROM books WHERE id=?) AND sid=? AND stamp=?",params![book,sid,j.stamp(0)],|r|r.get(0)).optional()?)
    }
    fn undo_changes(
        &self,
        book: i64,
        sid: &str,
        j: &Journal,
        op: &str,
        at: i64,
    ) -> Result<Vec<Value>> {
        let record = self.undo_record(book, sid, j)?.ok_or(Error::Conflict)?;
        let data: Value = serde_json::from_str(&record).map_err(|_| invalid())?;
        let event = data["event"].as_str().ok_or_else(invalid)?;
        let mut changes = vec![];
        let mut reverted = vec![];
        for row in data["records"].as_array().ok_or_else(invalid)? {
            let kind = row[0].as_str().ok_or_else(invalid)?;
            let id = row[1].as_str().ok_or_else(invalid)?;
            let current = j.head(kind, id).ok_or(Error::Conflict)?;
            if current.deleted || current.revision != row[2] {
                return Err(Error::Conflict);
            }
            let mut p = row[3].clone();
            let deleted = p.is_null();
            if deleted {
                p = json!({});
            }
            if kind == "reviewState" || kind == "sessionCard" {
                let card = if kind == "reviewState" {
                    id
                } else {
                    p["cardID"].as_str().ok_or_else(invalid)?
                };
                p["stateRevisionID"] =
                    json!(stable_id(&["entity-revision", op, "reviewState", card]));
            }
            let mut change = entity(op, kind, id, Some(&current.revision), &p, at);
            change["revision"]["deleted"] = json!(deleted);
            changes.push(change);
            reverted.push(&current.revision);
        }
        reverted.sort();
        changes.push(json!({"kind":"event","event":{"eventID":stable_id(&["review-undo-event",op,event]),"eventType":"reviewUndone","entityID":data["card"],"occurredAt":at,
            "payload":{"reviewEventID":event,"cardID":data["card"],"undoneAt":at,"revertedRevisionIDs":reverted}}}));
        Ok(changes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Draft;

    #[test]
    fn yesterday_cannot_be_graded_skipped_or_completed() {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("data");
        let local = Store::open(":memory:").unwrap();
        local
            .create(
                1,
                Draft {
                    title: "Question".into(),
                    body: "Answer".into(),
                },
            )
            .unwrap();
        local.export_current(1, &data).unwrap();
        let mut db = Store::open(":memory:").unwrap();
        let book = db.import_workspace(&data).unwrap().books[0];
        let note = db.tree(book).unwrap()[0].id;
        let block = db.card_blocks(book, note).unwrap().remove(0);
        let card = db.create_card(note, 1, &block.pick.block).unwrap();
        let scope = RoundScope {
            books: vec![book],
            sets: vec![],
            limit: 10,
        };
        let plan = db.round_plan(book, &scope).unwrap();
        let sid = db.start_round(book, &scope, &plan.token).unwrap();
        let before = db.study_round(book, &sid).unwrap();
        let j = db.journal(book).unwrap();
        let today = Day::new(&db.0, review::now(&db.0).unwrap()).unwrap();
        let tomorrow = db
            .view_at(book, &sid, &mut db.journal(book).unwrap(), today.end)
            .unwrap();
        assert!(tomorrow.expired && tomorrow.next.is_none() && !tomorrow.undo);
        assert_ne!(before.token, tomorrow.token);
        let at = today.start - 1000;
        let yesterday = Day::new(&db.0, at).unwrap();
        let session = j.head("studySession", &sid).unwrap();
        let mut past = session.payload.clone();
        past["startedAt"] = json!(at);
        past["reviewDayStart"] = json!(yesterday.start);
        past["reviewDayEnd"] = json!(yesterday.end);
        let op = Uuid::new_v4().to_string();
        let change = entity(
            &op,
            "studySession",
            &sid,
            Some(&session.revision),
            &past,
            at,
        );
        let (path, bytes) = seal(vec![(op, json!([change]))], at, j.next_writer().unwrap());
        db.append_cards(book, &j, at, &path, &bytes).unwrap();
        let view = db.study_round(book, &sid).unwrap();
        assert!(view.expired && view.next.is_none() && !view.undo);
        for action in [
            RoundAction::Skip { card: card.clone() },
            RoundAction::Rate {
                card,
                rating: "easy".into(),
                duration_ms: 300,
                learn_ahead: false,
            },
            RoundAction::Undo,
            RoundAction::Finish,
        ] {
            assert!(db.round_action(book, &sid, &view.token, action).is_err());
        }
        db.round_action(book, &sid, &view.token, RoundAction::Abandon)
            .unwrap();
        assert_eq!(db.due_cards(book).unwrap().len(), 1);
    }
}
