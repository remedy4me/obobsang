// SiYuan kernel/flashcard v2. The immutable JSON segments, not the optional
// SQLite snapshots, are authoritative. Never open imported snapshot databases.
mod basic;
mod faces;
mod manage;
pub use basic::{CardBlock, Direction, Pick, QaEdit};
pub use manage::{Management, Target};
mod fsrs;
mod round;
mod session;
pub use review::{StudyRating, StudyResult};
pub use round::{RoundAction, RoundPlan, RoundScope, RoundView};
mod review;
use crate::{Error, Result, Store};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json, value::RawValue};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

const SCHEMA: &str = "9daca988-e3e5-58dd-8f70-7a967e70916c";
const FIELD: &str = "b1b448f8-0e50-54ba-b576-8e2f8b569085";
const TEMPLATE: &str = "0e2ade93-c347-5a31-bb5d-b82307d9d7c5";
const MANIFEST: &str = concat!(
    r#"{"capabilities":["immutable-events","immutable-snapshots","operation-batches","sqlite-projection","versioned-entities","writer-isolated-segments"],"encoding":"canonical-json","formatVersion":2,"minimumClient":"3.9.0"}"#,
    "\n"
);

#[derive(Serialize)]
pub struct CardList {
    pub stamp: String,
    pub cards: Vec<Card>,
    pub sets: Vec<ReviewSet>,
    pub writable: bool,
    pub initialize: bool,
    pub skipped: usize,
}

#[derive(Serialize)]
pub struct Card {
    pub book: i64,
    pub held: bool,
    pub parts: Vec<CardBlock>,
    pub qa_direction: Option<Direction>,
    pub removed_direction: Option<Direction>,
    pub revision: String,
    pub eligible: bool,
    // Preset + class and remaining slots for selecting a filtered queue.
    pub allowance: Option<(String, u64)>,
    pub early: bool,
    pub ticket: String,
    pub prompt: Option<String>,
    pub direction: String,
    pub sibling_buried: bool,
    pub id: String,
    pub note: i64,
    pub title: String,
    pub block: String,
    pub content: String,
    pub state: String,
    pub due: i64,
    pub suspended: bool,
    pub buried_until: i64,
    pub sets: Vec<String>,
}

#[derive(Serialize)]
pub struct ReviewSet {
    pub id: String,
    pub name: String,
}

fn invalid() -> Error {
    Error::Invalid("闪卡日志不完整或校验失败")
}
fn digest(raw: &str) -> String {
    use std::fmt::Write;
    let mut result = String::with_capacity(64);
    for b in Sha256::digest(raw.as_bytes()) {
        let _ = write!(result, "{b:02x}");
    }
    result
}
fn stable_id(parts: &[&str]) -> String {
    let namespace = Uuid::from_u128(0x61cb11fd_bf3c_54b7_8574_06a8167cf3ea);
    let mut data = vec![];
    for part in parts {
        data.extend_from_slice(&(part.len() as u64).to_be_bytes());
        data.extend_from_slice(part.as_bytes());
    }
    Uuid::new_v5(&namespace, &data).to_string()
}

// Hash the canonical source bytes to retain Go's exact float representation.
fn checked(raw: &str, checksum: &str) -> Result<()> {
    if checksum.len() != 64 || !checksum.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(invalid());
    }
    let needle = format!(r#""checksum":"{checksum}""#);
    let normalized = raw.replacen(&needle, r#""checksum":"""#, 1);
    if digest(&normalized) != checksum {
        return Err(invalid());
    }
    Ok(())
}

#[derive(Deserialize)]
struct Segment<'a> {
    sealed: bool,
    #[serde(rename = "segmentID")]
    id: String,
    checksum: String,
    #[serde(rename = "formatVersion")]
    version: u32,
    #[serde(rename = "writerID")]
    writer: String,
    #[serde(rename = "startSequence")]
    start: u64,
    #[serde(rename = "endSequence")]
    end: u64,
    #[serde(borrow)]
    batches: Vec<&'a RawValue>,
}
#[derive(Deserialize)]
struct Batch<'a> {
    #[serde(rename = "batchID")]
    id: String,
    checksum: String,
    sequence: u64,
    #[serde(rename = "formatVersion")]
    version: u32,
    #[serde(rename = "writerID")]
    writer: String,
    #[serde(rename = "operationDigest")]
    digest: String,
    #[serde(borrow)]
    changes: &'a RawValue,
}
#[derive(Deserialize, PartialEq)]
struct Revision {
    #[serde(skip)]
    batch: usize,
    #[serde(rename = "entityType")]
    kind: String,
    #[serde(rename = "entityID")]
    id: String,
    #[serde(rename = "revisionID")]
    revision: String,
    #[serde(default, rename = "parentRevisionIDs")]
    parents: Vec<String>,
    deleted: bool,
    payload: Value,
}
#[derive(Default)]
struct Journal {
    history: review::History,
    batches: BTreeSet<String>,
    snapshot: Sha256,
    sessions: BTreeMap<usize, String>,
    pending: BTreeMap<String, Option<String>>,
    writers: BTreeMap<String, u64>,
    initialize: bool,
    active: bool,
    diverged: bool,
    entries: BTreeMap<(String, String), BTreeMap<String, Revision>>,
    // Some(owner) until the referenced parent has been replayed. A missing
    // writer must not make a descendant look safe to edit.
    parents: BTreeMap<String, Option<(String, String)>>,
}

impl Journal {
    fn segment(&mut self, raw: &str) -> Result<String> {
        crate::unique_json::check(raw).map_err(|_| invalid())?;
        let segment: Segment = serde_json::from_str(raw).map_err(|_| invalid())?;
        checked(raw.trim(), &segment.checksum)?;
        self.snapshot.update(segment.checksum.as_bytes());
        let previous = self
            .writers
            .insert(segment.writer.clone(), segment.end)
            .unwrap_or(0);
        if [&segment.writer, &segment.id]
            .iter()
            .any(|id| !Uuid::parse_str(id).is_ok_and(|value| value.to_string() == id.as_str()))
            || segment.version != 2
            || !segment.sealed
            || previous.checked_add(1) != Some(segment.start)
            || segment.start == 0
            || segment.batches.is_empty()
            || segment.end.checked_sub(segment.start) != Some(segment.batches.len() as u64 - 1)
        {
            return Err(invalid());
        }
        for (offset, b) in segment.batches.iter().enumerate() {
            let batch: Batch = serde_json::from_str(b.get()).map_err(|_| invalid())?;
            checked(b.get(), &batch.checksum)?;
            if batch.version != 2
                || batch.id.is_empty()
                || !self.batches.insert(batch.id)
                || batch.writer != segment.writer
                || batch.sequence != segment.start + offset as u64
                || digest(batch.changes.get()) != batch.digest
            {
                return Err(invalid());
            }
            let changes: Vec<Value> =
                serde_json::from_str(batch.changes.get()).map_err(|_| invalid())?;
            for mut change in changes {
                match change["kind"].as_str() {
                    Some("event") => match change["event"]["eventType"].as_str() {
                        Some("migrationActivated") => self.active = true,
                        Some("legacyDiverged") => self.diverged = true,
                        _ => self.history.event(&change["event"]),
                    },
                    Some("entityRevision") => {
                        let mut rev: Revision = serde_json::from_value(change["revision"].take())
                            .map_err(|_| invalid())?;
                        if !matches!(
                            rev.kind.as_str(),
                            "cardSchema"
                                | "cardTemplate"
                                | "cardSource"
                                | "cardSourceRef"
                                | "card"
                                | "reviewState"
                                | "reviewSet"
                                | "reviewSetMembership"
                                | "schedulerPreset"
                                | "studyPolicy"
                                | "studySession"
                                | "sessionCard"
                                | "tag"
                                | "tagAssignment"
                        ) {
                            continue;
                        }
                        rev.batch = self.batches.len();
                        if rev.kind == "sessionCard" && rev.payload["status"] == "reviewed" {
                            // An explicit one-card session has exactly one reviewed
                            // sessionCard in the reviewState operation.
                            self.sessions
                                .entry(rev.batch)
                                .and_modify(|v| v.clear())
                                .or_insert_with(|| rev.id.clone());
                        }
                        if rev.kind == "schedulerPreset" {
                            self.history.preset(&rev.revision, &rev.id);
                        }
                        // Writers can be replayed out of order. Retain only heads,
                        // including competing heads, instead of every old payload.
                        let heads = self
                            .entries
                            .entry((rev.kind.clone(), rev.id.clone()))
                            .or_default();
                        for parent in &rev.parents {
                            if parent == &rev.revision || parent.is_empty() {
                                return Err(invalid());
                            }
                            let found = heads.remove(parent).is_some();
                            self.parents.entry(parent.clone()).or_insert_with(|| {
                                (!found).then(|| (rev.kind.clone(), rev.id.clone()))
                            });
                        }
                        if let Some(owner) = self.parents.get_mut(&rev.revision) {
                            if owner
                                .take()
                                .is_none_or(|(kind, id)| kind != rev.kind || id != rev.id)
                            {
                                return Err(invalid());
                            }
                        } else if heads.insert(rev.revision.clone(), rev).is_some() {
                            return Err(invalid());
                        }
                    }
                    _ => return Err(invalid()),
                }
            }
        }
        Ok(format!(
            "storage/riff/v2/writers/{}/segments/{:020}-{:020}-{}.json",
            segment.writer, segment.start, segment.end, segment.id
        ))
    }
    fn head(&self, kind: &str, id: &str) -> Option<&Revision> {
        let mut heads = self.entries.get(&(kind.into(), id.into()))?.values();
        let head = heads.next()?;
        heads.next().is_none().then_some(head)
    }
    fn get(&self, kind: &str, id: &str) -> Option<&Value> {
        self.head(kind, id)
            .filter(|head| !head.deleted)
            .map(|head| &head.payload)
    }
    fn stamp(&self, book: i64) -> String {
        self.stamp_with(book, self.snapshot.clone())
    }
    fn stamp_with(&self, book: i64, snapshot: Sha256) -> String {
        canonical_digest(json!([book, self.initialize, snapshot.finalize().to_vec()]))
    }
    fn writable(&self) -> bool {
        self.initialize
            || self.active
                && !self.diverged
                && self
                    .get("cardSchema", SCHEMA)
                    .is_some_and(|s| s["builtinType"] == "block-flashcard")
                && self
                    .get("cardTemplate", TEMPLATE)
                    .is_some_and(|t| t["enabled"] == true)
    }
}

// Writer/segment pairs are unique to this operation, never replacing imported
// journal bytes. Only the known fixed quick-card schema is emitted.
fn quick_segment(block: &str, at: i64, writer: String) -> (String, String, Vec<u8>) {
    let operation = Uuid::new_v4().to_string();
    let source = stable_id(&["legacy-card-source", block]);
    let reference = stable_id(&["legacy-card-source-ref", &source, FIELD, block]);
    let id = stable_id(&["generated-card", &source, TEMPLATE, "legacy-quick"]);
    let revision =
        |kind: &str, entity: &str| stable_id(&["entity-revision", &operation, kind, entity]);
    let change = |kind: &str, entity: &str, payload: Value| {
        json!({"kind":"entityRevision","revision":{
            "entityType":kind,"entityID":entity,"revisionID":revision(kind,entity),"updatedAt":at,"deleted":false,"payload":payload
        }})
    };
    let changes = json!([
        change(
            "cardSourceRef",
            &reference,
            json!({"id":reference,"sourceID":source,"fieldID":FIELD,"entityType":"block","entityID":block,"role":"content","sort":0,"required":true})
        ),
        change(
            "cardSource",
            &source,
            json!({"id":source,"schemaID":SCHEMA,"sourceType":"block","primaryRefID":reference,"generationConfig":{"mode":"auto"},"status":"active"})
        ),
        change(
            "card",
            &id,
            json!({"id":id,"sourceID":source,"templateID":TEMPLATE,"variantKey":"legacy-quick","generationStatus":"active","flag":0,"createdAt":at,"updatedAt":at})
        ),
        change(
            "reviewState",
            &id,
            json!({"cardID":id,"state":"new","due":at,"stability":0,"difficulty":0,"elapsedDays":0,"scheduledDays":0,"reps":0,"lapses":0,"suspended":false,"stateRevisionID":revision("reviewState",&id)})
        )
    ]);
    let (path, bytes) = seal(vec![(operation, changes)], at, writer);
    (id, path, bytes)
}

// CanonicalJSON uses encoding/json's HTML and line-separator escaping.
// The checksums and final segment must cover exactly those same bytes.
fn encoded(value: &Value) -> String {
    let raw = value.to_string();
    if !raw.contains(['&', '<', '>', '\u{2028}', '\u{2029}']) {
        return raw;
    }
    raw.replace('&', r"\u0026")
        .replace('<', r"\u003c")
        .replace('>', r"\u003e")
        .replace('\u{2028}', r"\u2028")
        .replace('\u{2029}', r"\u2029")
}

// The kernel replays in (writerID, sequence) order. A random writer per
// edit can put grandchild revisions before their parents, leaving spurious
// conflicts in a rebuilt projection. Keep isolated immutable segments, but
// assign every new UUIDv8 writer a strictly increasing 48-bit prefix. The
// remaining 74 random bits keep concurrent independent copies distinct.
fn ordered_writer(rank: u64) -> String {
    let mut bytes = Uuid::new_v4().into_bytes();
    bytes[..6].copy_from_slice(&rank.to_be_bytes()[2..]);
    bytes[6] = (bytes[6] & 0x0f) | 0x80;
    Uuid::from_bytes(bytes).to_string()
}
impl Journal {
    fn next_writer(&self) -> Result<String> {
        let Some((latest, _)) = self.writers.last_key_value() else {
            return Ok(ordered_writer(1));
        };
        let id = Uuid::parse_str(latest).map_err(|_| invalid())?;
        let rank = ((id.as_u128() >> 80) as u64) + 1;
        if rank >= 1 << 48 || id.to_string() != *latest {
            return Err(invalid());
        }
        Ok(ordered_writer(rank))
    }
}
fn seal(operations: Vec<(String, Value)>, at: i64, writer: String) -> (String, Vec<u8>) {
    let segment = Uuid::new_v4().to_string();
    let mut batches = Vec::with_capacity(operations.len());
    for (operation, mut changes) in operations {
        changes.sort_all_objects();
        let mut batch = json!({"formatVersion":2,"batchID":Uuid::new_v4().to_string(),"operationID":operation,
            "operationDigest":digest(&encoded(&changes)),"deviceID":"obobsang","writerID":writer,
            "sequence":batches.len()+1,"recordedAt":at,"changes":changes,"checksum":""});
        batch.sort_all_objects();
        batch["checksum"] = json!(digest(&encoded(&batch)));
        batches.push(batch);
    }
    let end = batches.len();
    let mut data = json!({"formatVersion":2,"segmentID":segment,"writerID":writer,"startSequence":1,"endSequence":end,"sealed":true,"batches":batches,"checksum":""});
    data.sort_all_objects();
    data["checksum"] = json!(digest(&encoded(&data)));
    let path = format!(
        "storage/riff/v2/writers/{writer}/segments/00000000000000000001-{end:020}-{segment}.json"
    );
    (path, format!("{}\n", encoded(&data)).into_bytes())
}

fn canonical_digest(mut value: Value) -> String {
    value.sort_all_objects();
    digest(&value.to_string())
}

// kernel/flashcard/migration.go and migration_lifecycle.go. Reproduce only
// the empty-input plan with the stock 3.9.0 preset, never migrate legacy files.
fn bootstrap(at: i64) -> Result<(String, Vec<u8>)> {
    let deck = "20230218211946-2kw8jgx";
    let set = stable_id(&["legacy-review-set", deck]);
    let preset_id = stable_id(&["builtin", "legacy-default-preset"]);
    let preset = json!({
        "id":preset_id,"name":"Default","schedulerVersion":"go-fsrs-v3.3.1-fsrs6",
        "requestRetention":0.9,"maximumInterval":36500,"newLimit":20,"reviewLimit":200,
        "buryNewSiblings":true,"buryReviewSiblings":true,"leechThreshold":8,"leechAction":"tag",
        "weights":[0.40255,1.18385,3.173,15.69105,7.1949,0.5345,1.4604,0.0046,1.54575,
                   0.1192,1.01925,1.9395,0.11,0.29605,2.2698,0.2315,2.9898,0.51655,0.6621]
    });
    let seed = canonical_digest(json!({"legacyFormat":1,"inputFiles":[],"emptyDeckID":deck,
        "emptyDeckName":"Built-in Deck","preset":preset}));
    let migration = stable_id(&["legacy-migration-v1", &seed]);
    let prepare = format!("legacy-migration:{migration}:prepare");
    let activate = format!("legacy-migration:{migration}:activate");
    let entity = |kind: &str, id: &str, payload: Value| {
        json!({"kind":"entityRevision","revision":{
            "entityID":id,"entityType":kind,"updatedAt":0,"deleted":false,"payload":payload,
            "revisionID":stable_id(&["entity-revision",&prepare,kind,id])
        }})
    };
    let mut changes = vec![
        entity(
            "cardSchema",
            SCHEMA,
            json!({"id":SCHEMA,"createdAt":0,"updatedAt":0,
            "name":"Block Flashcard","builtinType":"block-flashcard","templateIDs":[TEMPLATE],
            "fields":[{"id":FIELD,"name":"Content","type":"block","required":true,"sort":0}]}),
        ),
        entity(
            "cardTemplate",
            TEMPLATE,
            json!({"id":TEMPLATE,"name":"Block Flashcard","schemaID":SCHEMA,
            "enabled":true,"answerMode":"auto","generationRule":{"mode":"static","variantKey":"legacy-quick"},
            "frontSpec":{"side":"front","type":"block"},"backSpec":{"side":"back","type":"block"},
            "contextPolicy":{"type":"block"}}),
        ),
        entity(
            "reviewSet",
            &set,
            json!({"id":set,"name":"Built-in Deck","legacyDeckID":deck,
            "defaultReviewMode":"normal","newLimit":20,"reviewLimit":200}),
        ),
        entity("schedulerPreset", &preset_id, preset),
    ];
    let record = canonical_digest(json!(changes));
    // A drift in IDs, defaults or canonical encoding must not produce an
    // incompatible initial migration with the same operation identity.
    if record != "9779c0359d054302f6a3a772a7796a45784b2d9bbc626ba5edf6cdb5669c755b" {
        return Err(Error::Invalid("默认闪卡配置与原版摘要不一致"));
    }
    let prepared = stable_id(&["migration-prepared-event", &migration]);
    let activated = stable_id(&["migration-activated-event", &migration, &record]);
    let event = |id: &str, kind: &str, payload: Value| {
        json!({"kind":"event","event":{
            "eventID":id,"entityID":migration,"eventType":kind,"occurredAt":0,"payload":payload
        }})
    };
    changes.push(event(&prepared,"migrationPrepared",json!({"migrationID":migration,"legacyFormat":1,
        "inputFiles":[],"recordDigest":record,"entityCount":4,"reviewEventCount":0,"minimumClient":"3.9.0",
        "migrationAlgorithm":"legacy-quick-v1"})));
    let activation = event(
        &activated,
        "migrationActivated",
        json!({"migrationID":migration,
        "preparedEventID":prepared,"inputFiles":null,"recordDigest":record,"formatVersion":2,
        "minimumClient":"3.9.0","validationMethod":"authority-digest+sqlite-quick-check-v1"}),
    );
    Ok(seal(
        vec![(prepare, json!(changes)), (activate, json!([activation]))],
        at,
        ordered_writer(0),
    ))
}

// Riff cards are keyed by block ID across the workspace. Determine ownership
// before filtering by notebook or trash, so a duplicate can never take over the
// original card's schedule. Do not fetch any document text for ambiguous IDs.
const CARD_OWNER: &str = "
    WITH owner AS (
        SELECT count(*) AS matches, min(s.note) AS note
        FROM source_blocks s
        JOIN main.notes n ON n.id=s.note
        JOIN main.books b ON b.id=n.book
        WHERE s.block=?2 AND b.workspace=(SELECT workspace FROM books WHERE id=?1)
    )
    SELECT owner.matches, n.id, n.title, n.structure, n.revision, n.book FROM owner
    LEFT JOIN notes n ON owner.matches=1 AND n.id=owner.note AND (?3 OR n.book=?1) AND n.trash=0";

// The block index stores distinct (block, note) pairs, so a malformed document
// with the same ID twice must also be detected inside the document tree.
fn unique_block<'a>(doc: &'a Value, id: &str) -> Option<&'a Value> {
    let mut found = None;
    let mut stack = vec![doc];
    while let Some(node) = stack.pop() {
        if node["ID"] == id && found.replace(node).is_some() {
            return None;
        }
        if let Some(children) = node["Children"].as_array() {
            stack.extend(children)
        }
    }
    found
}

fn text(node: &Value, out: &mut String) {
    match node["Type"].as_str() {
        Some(
            "NodeKramdownSpanIAL"
            | "NodeKramdownBlockIAL"
            | "NodeMathBlockOpenMarker"
            | "NodeMathBlockCloseMarker",
        ) => return,
        Some("NodeTextMark") => out.push_str(&crate::siyuan::mark_text(node)),
        _ => {
            if let Some(text) = node["Data"].as_str() {
                out.push_str(text);
            }
        }
    }
    if let Some(nodes) = node["Children"].as_array() {
        for child in nodes {
            text(child, out)
        }
    }
    if matches!(
        node["Type"].as_str(),
        Some("NodeParagraph" | "NodeHeading" | "NodeHardBreak" | "NodeSoftBreak")
    ) {
        out.push('\n')
    }
}

impl Store {
    fn journal(&self, book: i64) -> Result<Journal> {
        let mut journal = Journal::default();
        let manifest:Option<Vec<u8>>=self.0.query_row("SELECT coalesce(edited,data) FROM resources JOIN books b USING(workspace) WHERE b.id=? AND path='storage/riff/v2/manifest.json'",[book],|row|row.get(0)).optional()?;
        if manifest.is_none() {
            journal.initialize=self.0.query_row(
                "SELECT EXISTS(SELECT 1 FROM books b JOIN workspace_origins o USING(workspace)
                 WHERE b.id=? AND o.full_import=1 AND NOT EXISTS(
                 SELECT 1 FROM resources r WHERE r.workspace=b.workspace AND r.path GLOB 'storage/riff/*'))",
                [book], |row|row.get(0))?;
            return Ok(journal);
        }
        if manifest.as_deref() != Some(MANIFEST.as_bytes()) {
            return Err(Error::Invalid("暂不支持此版本的闪卡库"));
        }
        let mut stmt=self.0.prepare("SELECT coalesce(edited,data),path FROM resources JOIN books b USING(workspace) WHERE b.id=? AND path GLOB 'storage/riff/v2/writers/*/segments/*.json' ORDER BY path")?;
        let mut rows = stmt.query([book])?;
        while let Some(row) = rows.next()? {
            let bytes = row.get_ref(0)?.as_blob().map_err(|_| invalid())?;
            if bytes.len() > 64 * 1024 * 1024 {
                return Err(invalid());
            }
            let expected = journal.segment(std::str::from_utf8(bytes).map_err(|_| invalid())?)?;
            if expected != row.get_ref(1)?.as_str().map_err(|_| invalid())? {
                return Err(invalid());
            }
        }
        if journal.parents.values().any(Option::is_some)
            || journal.entries.values().any(BTreeMap::is_empty)
        {
            return Err(invalid());
        }
        journal.pending = journal.pending_sessions();
        Ok(journal)
    }

    pub fn create_card(&self, id: i64, revision: i64, block: &str) -> Result<String> {
        let tx = self.0.unchecked_transaction()?;
        let note = self.get(id)?;
        if note.trash || note.revision != revision {
            return Err(Error::Conflict);
        }
        let doc = self.document(id, revision)?;
        let node = unique_block(&doc, block).ok_or(Error::Invalid("目标块缺失或 ID 不唯一"))?;
        let mut content = String::new();
        text(node, &mut content);
        if content.trim().is_empty()
            || !matches!(node["Type"].as_str(), Some("NodeParagraph" | "NodeHeading"))
            || block.len() != 22
            || !block.as_bytes()[..14].iter().all(u8::is_ascii_digit)
            || block.as_bytes()[14] != b'-'
            || !block.as_bytes()[15..].iter().all(u8::is_ascii_alphanumeric)
        {
            return Err(Error::Invalid("请使用带有思源块 ID 的非空段落或标题"));
        }
        let journal = self.journal(note.book)?;
        if !journal.writable() {
            return Err(Error::Invalid("需先导入含已启用 v2 闪卡库的工作空间"));
        }
        let owner: Option<i64> =
            tx.query_row(CARD_OWNER, params![note.book, block, false], |row| {
                row.get(1)
            })?;
        if owner != Some(id) {
            return Err(Error::Invalid("工作空间中块 ID 不唯一"));
        }
        let source = stable_id(&["legacy-card-source", block]);
        if journal.entries.contains_key(&("cardSource".into(), source)) {
            return Err(Error::Invalid("该块已有制卡记录，请在原版中管理"));
        }
        let at = self.0.query_row(
            "SELECT CAST(unixepoch('subsec')*1000 AS INTEGER)",
            [],
            |row| row.get(0),
        )?;
        let (card, path, bytes) = quick_segment(block, at, journal.next_writer()?);
        self.append_cards(note.book, &journal, at, &path, &bytes)?;
        tx.commit()?;
        Ok(card)
    }

    // All callers hold one SQLite transaction, including a possible first-card migration.
    fn append_cards(
        &self,
        book: i64,
        journal: &Journal,
        at: i64,
        path: &str,
        bytes: &[u8],
    ) -> Result<()> {
        if !journal.writable() {
            return Err(Error::Invalid("当前闪卡库不可写"));
        }
        let tx = &self.0;
        let append = |path: &str, bytes: &[u8]| -> Result<()> {
            let inserted = tx.execute(
                "INSERT INTO resources(workspace,path,data,edited)
                        SELECT workspace,?,x'',? FROM books WHERE id=?",
                params![path, bytes, book],
            )?;
            if inserted != 1 {
                return Err(invalid());
            }
            Ok(())
        };
        if journal.initialize {
            let (path, bytes) = bootstrap(at)?;
            let mut check = Journal::default();
            check.segment(std::str::from_utf8(&bytes).map_err(|_| invalid())?)?;
            if !check.writable()
                || tx.query_row("PRAGMA quick_check", [], |r| r.get::<_, String>(0))? != "ok"
            {
                return Err(invalid());
            }
            append("storage/riff/v2/manifest.json", MANIFEST.as_bytes())?;
            append(&path, &bytes)?;
        }
        append(path, bytes)
    }

    pub fn cards(&self, book: i64) -> Result<CardList> {
        let tx = self.0.unchecked_transaction()?;
        let result = self.card_list(book, &self.journal(book)?, None, review::now(&tx)?)?;
        tx.commit()?;
        Ok(result)
    }

    fn card_list(
        &self,
        book: i64,
        journal: &Journal,
        only: Option<&str>,
        now: i64,
    ) -> Result<CardList> {
        self.card_catalog(book, journal, now, None, |id| {
            only.is_none_or(|selected| id == selected)
        })
    }
    fn card_catalog(
        &self,
        book: i64,
        journal: &Journal,
        now: i64,
        scope: Option<&BTreeSet<i64>>,
        include: impl Fn(&str) -> bool,
    ) -> Result<CardList> {
        let day = session::Day::new(&self.0, now)?;
        let budget = journal.history.usage(day);
        let refs = faces::References::new(journal);
        let snapshot = journal.stamp(book);
        let mut result = CardList {
            stamp: snapshot.clone(),
            cards: vec![],
            sets: vec![],
            writable: journal.writable(),
            initialize: journal.initialize,
            skipped: 0,
        };
        let mut memberships: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (kind, id) in journal.entries.keys() {
            if let Some(payload) = journal.get(kind, id) {
                if kind == "reviewSet" {
                    result.sets.push(ReviewSet {
                        id: id.clone(),
                        name: payload["name"].as_str().unwrap_or(id).into(),
                    });
                } else if kind == "reviewSetMembership"
                    && payload["mode"] == "include"
                    && let (Some(card), Some(set)) =
                        (payload["cardID"].as_str(), payload["reviewSetID"].as_str())
                {
                    memberships.entry(card.into()).or_default().push(set.into());
                }
            }
        }
        let mut query = self.0.prepare(CARD_OWNER)?;
        for (kind, id) in journal.entries.keys() {
            if kind != "card" || !include(id) {
                continue;
            }
            let Some(face) = refs.resolve(journal, id, &mut query, book, scope)? else {
                result.skipped += 1;
                continue;
            };
            let book = face.book;
            let Some(state) = journal.get("reviewState", id) else {
                result.skipped += 1;
                continue;
            };
            let revision = state["stateRevisionID"]
                .as_str()
                .unwrap_or_default()
                .to_owned();
            let preset = journal.preset_for(&self.0, face.note, id)?;
            let new = state["state"] == "new";
            let allowance = preset.and_then(|p| {
                budget
                    .remaining(p, id, new)
                    .map(|left| (format!("{}:{}", p.id, new), left))
            });
            let held = journal.held(id);
            let enabled = !held
                && journal.ready(id, now)
                && preset.is_some()
                && allowance.as_ref().is_none_or(|(_, left)| *left > 0);
            let due = state["due"].as_i64().unwrap_or_default();
            let eligible = enabled && due <= now;
            let early = enabled && due > now && due < day.end && journal.session(id, day).is_some();
            let ticket = canonical_digest(json!([
                if scope.is_some() {
                    journal.stamp(book)
                } else {
                    snapshot.clone()
                },
                book,
                id,
                face.versions,
                face.title,
                face.prompt,
                face.content,
                day.start,
                day.end,
                preset.map(|p| &p.revision)
            ]));
            let (qa_direction, removed_direction) = if face.prompt.is_some() {
                basic::directions(journal, id)?
            } else {
                (None, None)
            };
            result.cards.push(Card {
                book,
                held,
                parts: face.parts,
                qa_direction,
                removed_direction,
                revision,
                eligible,
                allowance,
                early,
                ticket,
                prompt: face.prompt,
                direction: face.direction,
                sibling_buried: state["buriedReason"] == "sibling",
                id: id.clone(),
                note: face.note,
                title: face.title,
                block: face.block,
                content: face.content,
                state: state["state"].as_str().unwrap_or_default().into(),
                due,
                suspended: state["suspended"].as_bool().unwrap_or_default(),
                buried_until: state["buriedUntil"].as_i64().unwrap_or_default(),
                sets: memberships.remove(id).unwrap_or_default(),
            });
        }
        result.cards.sort_by_key(|card| card.due);
        Ok(result)
    }
}

#[test]
fn replay_validates_segment_and_preserves_deterministic_card_identity() {
    let block = "20241231000000-abc1234";
    let (card, path, data) = quick_segment(block, 1722100000000, ordered_writer(1));
    let (same, other_path, _) = quick_segment(block, 1722100010000, ordered_writer(1));
    assert_eq!(card, same);
    assert_ne!(path, other_path);
    let raw = std::str::from_utf8(&data).unwrap();
    let mut journal = Journal::default();
    assert_eq!(journal.segment(raw).unwrap(), path);
    let source = journal.get("card", &card).unwrap()["sourceID"]
        .as_str()
        .unwrap();
    let reference = journal.get("cardSource", source).unwrap()["primaryRefID"]
        .as_str()
        .unwrap();
    assert_eq!(
        journal.get("cardSourceRef", reference).unwrap()["entityID"],
        block
    );
    assert_eq!(journal.get("reviewState", &card).unwrap()["reps"], 0);
    assert!(journal.segment(&raw.replace("abc1234", "xyz1234")).is_err());
    assert!(journal.segment(&raw[..raw.len() - 8]).is_err());
}

#[test]
fn successive_writers_follow_imported_heads_even_without_clock_progress() {
    let mut journal = Journal::default();
    let mut previous = "fffeffff-ffff-5fff-8fff-ffffffffffff".to_string();
    journal.writers.insert(previous.clone(), 9);
    for _ in 0..50 {
        let writer = journal.next_writer().unwrap();
        assert!(writer > previous);
        assert_ne!(writer, journal.next_writer().unwrap());
        let (_, path, bytes) = quick_segment(&format!("<&>{writer}"), 100, writer.clone());
        let raw = std::str::from_utf8(&bytes).unwrap();
        assert!(raw.contains(r"\u003c\u0026\u003e"));
        assert_eq!(journal.segment(raw).unwrap(), path);
        previous = writer;
    }
    journal
        .writers
        .insert("ffffffff-ffff-5fff-8fff-ffffffffffff".into(), 4);
    assert!(journal.next_writer().is_err());
    journal.writers.insert("invalid".into(), 1);
    assert!(journal.next_writer().is_err());
}
