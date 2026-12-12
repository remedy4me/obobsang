// A normal session with one explicit card. It is created only when a rating
// actually schedules another step today. Browsing and self-tests write nothing.
use super::{Card, Journal, Revision, digest, invalid, stable_id};
use crate::{Error, Result};
use rusqlite::Connection;
use serde_json::{Value, json};
use uuid::Uuid;

#[derive(Clone, Copy)]
pub(super) struct Day {
    pub start: i64,
    pub end: i64,
}
impl Day {
    pub fn new(db: &Connection, at: i64) -> Result<Self> {
        // Move by a calendar day in local time before converting to UTC (DST).
        let day = db.query_row(
            "SELECT
          unixepoch(?1,'unixepoch','localtime','start of day','utc')*1000,
          unixepoch(?1,'unixepoch','localtime','start of day','+1 day','utc')*1000",
            [at / 1000],
            |r| {
                Ok(Self {
                    start: r.get(0)?,
                    end: r.get(1)?,
                })
            },
        )?;
        if !(day.start..day.end).contains(&at)
            || !(23 * 3600000..=25 * 3600000).contains(&(day.end - day.start))
        {
            return Err(Error::Invalid("当前本地复习日边界无效"));
        }
        Ok(day)
    }
}
fn learning(state: &Value) -> bool {
    matches!(state["state"].as_str(), Some("learning" | "relearning"))
}

impl Journal {
    // session_repeat.go requires BOTH current heads to come from the same
    // operation batch. A later manual change, undo or sibling burial breaks it.
    pub(super) fn session(&self, card: &str, day: Day) -> Option<(&Revision, &Revision)> {
        let state = self.head("reviewState", card)?;
        let sc = self.head("sessionCard", self.sessions.get(&state.batch)?)?;
        let sid = sc.payload["sessionID"].as_str()?;
        let session = self.head("studySession", sid)?;
        let s = &session.payload;
        let ids = json!([card]);
        if !sid.starts_with("obobsang-")
            || sc.deleted
            || session.deleted
            || state.deleted
            || sc.batch != state.batch
            || sc.payload["id"] != sc.id
            || sc.payload["status"] != "reviewed"
            || sc.id != stable_id(&["session-card", sid, card])
            || sc.payload["cardID"] != card
            || sc.payload["sort"] != 0
            || sc.payload["stateRevisionID"].as_str()?.is_empty()
            || s["id"] != sid
            || s["reviewMode"] != "normal"
            || s["status"] != "active"
            || s["cardIDs"] != ids
            || s["selectionDigest"] != digest(&ids.to_string())
            || s["reviewDayStart"] != day.start
            || s["reviewDayEnd"] != day.end
            || !s["endedAt"].is_null()
            || s["includeSuspended"] != false
            || s["includeBuried"] != false
            || s["includePaused"] != false
            || !learning(&state.payload)
            || state.payload["due"].as_i64()? <= 0
            || state.payload["lastReview"].as_i64()? < day.start
            || s["startedAt"].as_i64()? > state.payload["lastReview"].as_i64()?
        {
            return None;
        }
        Some((session, sc))
    }
}

pub(super) fn entity(
    op: &str,
    kind: &str,
    id: &str,
    parent: Option<&str>,
    payload: &Value,
    at: i64,
) -> Value {
    let mut change = json!({"kind":"entityRevision","revision":{"entityType":kind,"entityID":id,
       "revisionID":stable_id(&["entity-revision",op,kind,id]),"deleted":false,"payload":payload,"updatedAt":at}});
    if let Some(parent) = parent {
        change["revision"]["parentRevisionIDs"] = json!([parent]);
    }
    change
}

pub(super) struct Review<'a> {
    pub journal: &'a Journal,
    pub op: &'a str,
    pub card: &'a Card,
    pub at: i64,
    pub day: Day,
}

impl Review<'_> {
    pub fn session(
        &self,
        after: &Value,
        changes: &mut Vec<Value>,
        ops: &mut Vec<(String, Value)>,
    ) -> Result<Option<String>> {
        let id = &self.card.id;
        let at = self.at;
        let more = learning(after)
            && after["suspended"] == false
            && after["due"].as_i64().ok_or_else(invalid)? < self.day.end;
        let (sid, parent, mut payload) = if let Some((session, sc)) =
            self.journal.session(id, self.day)
        {
            if !more {
                let mut end = session.payload.clone();
                end["status"] = json!("completed");
                end["endedAt"] = json!(at);
                let op = Uuid::new_v4().to_string();
                let finish = entity(
                    &op,
                    "studySession",
                    &session.id,
                    Some(&session.revision),
                    &end,
                    at,
                );
                ops.push((op, json!([finish])));
            }
            (session.id.clone(), sc.revision.clone(), sc.payload.clone())
        } else if more {
            let sid = format!("obobsang-{}", Uuid::new_v4());
            let start = Uuid::new_v4().to_string();
            let session = json!({"id":sid,"cardIDs":[id],"reviewMode":"normal","status":"active","seed":sid,
                "newLimit":1,"reviewLimit":1,"includeSuspended":false,"includeBuried":false,"includePaused":false,
                "selectionDigest":digest(&json!([id]).to_string()),"startedAt":at,
                "reviewDayStart":self.day.start,"reviewDayEnd":self.day.end});
            let scid = stable_id(&["session-card", &sid, id]);
            let initial = json!({"id":scid,"sessionID":sid,"cardID":id,"stateRevisionID":self.card.revision,"sort":0,"status":"queued"});
            let queued = entity(&start, "sessionCard", &scid, None, &initial, at);
            let parent = queued["revision"]["revisionID"]
                .as_str()
                .ok_or_else(invalid)?
                .to_owned();
            let create = entity(&start, "studySession", &sid, None, &session, at);
            ops.insert(0, (start, json!([create, queued])));
            (sid, parent, initial)
        } else {
            return Ok(None);
        };
        payload["status"] = json!("reviewed");
        let scid = payload["id"].as_str().ok_or_else(invalid)?;
        changes.push(entity(
            self.op,
            "sessionCard",
            scid,
            Some(&parent),
            &payload,
            at,
        ));
        Ok(Some(sid))
    }

    pub fn bury(
        &self,
        source: &str,
        preset: &Value,
        changes: &mut Vec<Value>,
    ) -> Result<Vec<String>> {
        let new = preset["buryNewSiblings"].as_bool().ok_or_else(invalid)?;
        let review = preset["buryReviewSiblings"].as_bool().ok_or_else(invalid)?;
        let mut buried = Vec::new();
        if !new && !review {
            return Ok(buried);
        }
        for ((kind, id), heads) in &self.journal.entries {
            if kind != "card"
                || *id == self.card.id
                || !heads
                    .values()
                    .any(|h| !h.deleted && h.payload["sourceID"] == source)
            {
                continue;
            }
            let conflict = || Error::Invalid("同源卡存在冲突或排期不完整，未保存本次评分");
            let sibling = self.journal.get("card", id).ok_or_else(conflict)?;
            if sibling["id"] != *id {
                return Err(conflict());
            }
            if sibling["generationStatus"] != "active" {
                continue;
            }
            let current = self.journal.head("reviewState", id).ok_or_else(conflict)?;
            let state = &current.payload;
            if current.deleted
                || !super::review::supported(state)
                || state["cardID"] != *id
                || state["stateRevisionID"] != current.revision
            {
                return Err(conflict());
            }
            let apply = match state["state"].as_str() {
                Some("new" | "learning") => new,
                Some("review" | "relearning") => review,
                _ => return Err(conflict()),
            };
            if !apply
                || state["suspended"].as_bool().ok_or_else(conflict)?
                || state
                    .get("buriedUntil")
                    .map_or(Some(0), Value::as_i64)
                    .ok_or_else(conflict)?
                    >= self.day.end
            {
                continue;
            }
            if self.journal.held(id) {
                return Err(Error::Invalid("同源卡正在其他复习会话中，暂时无法搁置"));
            }
            let mut updated = state.clone();
            updated["buriedUntil"] = json!(self.day.end);
            updated["buriedReason"] = json!("sibling");
            updated["stateRevisionID"] =
                json!(stable_id(&["entity-revision", self.op, "reviewState", id]));
            changes.push(entity(
                self.op,
                "reviewState",
                id,
                Some(&current.revision),
                &updated,
                self.at,
            ));
            buried.push(id.clone());
        }
        Ok(buried)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Draft, Store,
        cards::{StudyRating, review::now, seal},
    };
    use tempfile::tempdir;

    #[test]
    fn review_day_follows_local_midnights() {
        use chrono::{Local, TimeZone};
        let db = Connection::open_in_memory().unwrap();
        // America/New_York changes offset on both dates. This also runs in
        // zones without DST and doesn't mutate the process timezone.
        for (m, d) in [(3, 8), (11, 1)] {
            let timestamp = |d, h| {
                Local
                    .with_ymd_and_hms(2026, m, d, h, 0, 0)
                    .earliest()
                    .map(|dt| dt.timestamp_millis())
            };
            let (Some(start), Some(end)) = (timestamp(d, 0), timestamp(d + 1, 0)) else {
                continue;
            };
            let day = Day::new(&db, timestamp(d, 12).unwrap()).unwrap();
            assert_eq!((day.start, day.end), (start, end));
            assert_eq!(Day::new(&db, end - 1).unwrap().start, start);
            assert_eq!(Day::new(&db, end).unwrap().start, end);
        }
    }

    fn fixture() -> (Store, i64, Card) {
        let root = tempdir().unwrap();
        let data = root.path().join("data");
        let db = Store::open(":memory:").unwrap();
        db.create(
            1,
            Draft {
                title: "QA".into(),
                body: "Answer".into(),
            },
        )
        .unwrap();
        db.export_current(1, &data).unwrap();
        let mut db = Store::open(":memory:").unwrap();
        let book = db.import_workspace(&data).unwrap().books[0];
        let note = db.tree(book).unwrap()[0].id;
        let doc = db.document(note, 1).unwrap();
        db.create_card(note, 1, doc["Children"][0]["ID"].as_str().unwrap())
            .unwrap();
        let c = db.due_cards(book).unwrap().remove(0);
        (db, book, c)
    }

    fn append(db: &Store, book: i64, changes: Value) {
        let (path, bytes) = seal(
            vec![(Uuid::new_v4().to_string(), changes)],
            now(&db.0).unwrap(),
            db.journal(book).unwrap().next_writer().unwrap(),
        );
        db.0.execute("INSERT INTO resources(workspace,path,data,edited) SELECT workspace,?,x'',? FROM books WHERE id=?",
            rusqlite::params![path,bytes,book]).unwrap();
    }

    #[test]
    fn burial_policy_and_conflicting_siblings() {
        let (db, book, c) = fixture();
        let at = now(&db.0).unwrap();
        let day = Day::new(&db.0, at).unwrap();
        let j = db.journal(book).unwrap();
        let source = j.get("card", &c.id).unwrap()["sourceID"].as_str().unwrap();
        let mut ops = vec![];
        for (id, kind) in [
            ("fresh", "new"),
            ("learn", "learning"),
            ("review", "review"),
            ("again", "relearning"),
            ("suspended", "new"),
            ("later", "new"),
        ] {
            let mut state = j.get("reviewState", &c.id).unwrap().clone();
            state["state"] = json!(kind);
            state["cardID"] = json!(id);
            state["stateRevisionID"] =
                json!(stable_id(&["entity-revision", "setup", "reviewState", id]));
            state["suspended"] = json!(id == "suspended");
            if id == "later" {
                state["buriedUntil"] = json!(day.end + 1);
            }
            let card = json!({"id":id,"sourceID":source,"generationStatus":"active"});
            ops.push(entity("setup", "card", id, None, &card, at));
            ops.push(entity("setup", "reviewState", id, None, &state, at));
        }
        append(&db, book, Value::Array(ops));
        let current = db.journal(book).unwrap();
        let review = Review {
            journal: &current,
            op: "review",
            card: &c,
            at,
            day,
        };
        for (new, expected) in [(true, ["fresh", "learn"]), (false, ["again", "review"])] {
            let mut changes = vec![];
            let preset = json!({"buryNewSiblings":new,"buryReviewSiblings":!new});
            assert_eq!(
                review.bury(source, &preset, &mut changes).unwrap(),
                expected
            );
            for change in changes {
                let state = &change["revision"]["payload"];
                assert_eq!(state["buriedReason"], "sibling");
                assert_eq!(state["buriedUntil"], day.end);
                assert_eq!(state["stateRevisionID"], change["revision"]["revisionID"]);
            }
        }
        // A second independent review head for a sibling must roll back
        // the whole rating, even if the rated card itself is unambiguous.
        let mut extra = current.get("reviewState", "fresh").unwrap().clone();
        extra["stateRevisionID"] = json!(stable_id(&[
            "entity-revision",
            "fork",
            "reviewState",
            "fresh"
        ]));
        append(
            &db,
            book,
            json!([entity("fork", "reviewState", "fresh", None, &extra, at)]),
        );
        let count = || {
            db.0.query_row("SELECT count(*) FROM resources", [], |r| r.get::<_, i64>(0))
                .unwrap()
        };
        let before = count();
        assert!(db.review_card(book, &c.id, &c.revision, "good", 1).is_err());
        assert_eq!(count(), before);
        assert_eq!(
            db.journal(book)
                .unwrap()
                .head("reviewState", &c.id)
                .unwrap()
                .revision,
            c.revision
        );
    }

    #[test]
    fn unrelated_revision_cannot_inherit_early_learning() {
        let (db, book, c) = fixture();
        let request = StudyRating {
            book,
            card: c.id.clone(),
            revision: c.revision,
            ticket: c.ticket,
            rating: "again".into(),
            duration_ms: 1,
            learn_ahead: false,
        };
        db.study_card(request).unwrap();
        let j = db.journal(book).unwrap();
        let state = j.head("reviewState", &c.id).unwrap();
        let at = now(&db.0).unwrap();
        let mut copy = state.payload.clone();
        copy["stateRevisionID"] = json!(stable_id(&[
            "entity-revision",
            "manual",
            "reviewState",
            &c.id
        ]));
        append(
            &db,
            book,
            json!([entity(
                "manual",
                "reviewState",
                &c.id,
                Some(&state.revision),
                &copy,
                at
            )]),
        );
        assert!(!db.cards(book).unwrap().cards[0].early);
        append(
            &db,
            book,
            json!([entity(
                "broken",
                "sessionCard",
                "bad",
                Some("absent"),
                &json!({}),
                at
            )]),
        );
        assert!(db.cards(book).is_err());
    }
}
