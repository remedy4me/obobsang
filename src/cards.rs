// SiYuan kernel/flashcard v2. The immutable JSON segments, not the optional
// SQLite snapshots, are authoritative. Never open imported snapshot databases.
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
    pub cards: Vec<Card>,
    pub sets: Vec<ReviewSet>,
    pub writable: bool,
    pub skipped: usize,
}

#[derive(Serialize)]
pub struct Card {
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
    active: bool,
    diverged: bool,
    entries: BTreeMap<(String, String), BTreeMap<String, Revision>>,
    parents: BTreeSet<String>,
}

impl Journal {
    fn segment(&mut self, raw: &str) -> Result<()> {
        let segment: Segment = serde_json::from_str(raw).map_err(|_| invalid())?;
        checked(raw.trim(), &segment.checksum)?;
        if segment.version != 2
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
                        _ => (),
                    },
                    Some("entityRevision") => {
                        let rev: Revision = serde_json::from_value(change["revision"].take())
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
                        ) {
                            continue;
                        }
                        // Writers can be replayed out of order. Retain only heads,
                        // including competing heads, instead of every old payload.
                        let heads = self
                            .entries
                            .entry((rev.kind.clone(), rev.id.clone()))
                            .or_default();
                        for parent in &rev.parents {
                            self.parents.insert(parent.clone());
                            heads.remove(parent);
                        }
                        if heads.get(&rev.revision).is_some_and(|prev| prev != &rev) {
                            return Err(invalid());
                        }
                        if !self.parents.contains(&rev.revision) {
                            heads.insert(rev.revision.clone(), rev);
                        }
                    }
                    _ => return Err(invalid()),
                }
            }
        }
        Ok(())
    }
    fn get(&self, kind: &str, id: &str) -> Option<&Value> {
        let mut heads = self.entries.get(&(kind.into(), id.into()))?.values();
        let head = heads.next()?;
        (!head.deleted && heads.next().is_none()).then_some(&head.payload)
    }
    fn writable(&self) -> bool {
        self.active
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
fn quick_segment(block: &str, at: i64) -> (String, String, Vec<u8>) {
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
    let mut changes = json!([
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
    changes.sort_all_objects();
    let writer = Uuid::new_v4().to_string();
    let segment = Uuid::new_v4().to_string();
    let mut batch = json!({"formatVersion":2,"batchID":Uuid::new_v4().to_string(),"operationID":operation,
        "operationDigest":digest(&changes.to_string()),"deviceID":"obobsang","writerID":writer,
        "sequence":1,"recordedAt":at,"changes":changes,"checksum":""});
    batch.sort_all_objects();
    batch["checksum"] = json!(digest(&batch.to_string()));
    let mut data = json!({"formatVersion":2,"segmentID":segment,"writerID":writer,"startSequence":1,"endSequence":1,"sealed":true,"batches":[batch],"checksum":""});
    data.sort_all_objects();
    data["checksum"] = json!(digest(&data.to_string()));
    let path = format!(
        "storage/riff/v2/writers/{writer}/segments/00000000000000000001-00000000000000000001-{segment}.json"
    );
    (id, path, format!("{data}\n").into_bytes())
}

fn find_block<'a>(node: &'a Value, id: &str) -> Option<&'a Value> {
    if node["ID"] == id {
        return Some(node);
    }
    node["Children"]
        .as_array()?
        .iter()
        .find_map(|n| find_block(n, id))
}

fn text(node: &Value, out: &mut String) {
    if let Some(s) = node["TextMarkTextContent"]
        .as_str()
        .or_else(|| node["Data"].as_str())
    {
        out.push_str(s)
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
        let manifest:Option<Vec<u8>>=self.0.query_row("SELECT data FROM resources JOIN books b USING(workspace) WHERE b.id=? AND path='storage/riff/v2/manifest.json'",[book],|row|row.get(0)).optional()?;
        if manifest.is_none() {
            return Ok(journal);
        }
        if manifest.as_deref() != Some(MANIFEST.as_bytes()) {
            return Err(Error::Invalid("暂不支持此版本的闪卡库"));
        }
        let mut stmt=self.0.prepare("SELECT coalesce(edited,data) FROM resources JOIN books b USING(workspace) WHERE b.id=? AND path GLOB 'storage/riff/v2/writers/*/segments/*.json' ORDER BY path")?;
        let mut rows = stmt.query([book])?;
        while let Some(row) = rows.next()? {
            let bytes = row.get_ref(0)?.as_blob().map_err(|_| invalid())?;
            if bytes.len() > 64 * 1024 * 1024 {
                return Err(invalid());
            }
            journal.segment(std::str::from_utf8(bytes).map_err(|_| invalid())?)?;
        }
        Ok(journal)
    }

    pub fn create_card(&self, id: i64, revision: i64, block: &str) -> Result<String> {
        let tx = self.0.unchecked_transaction()?;
        let note = self.get(id)?;
        if note.trash || note.revision != revision {
            return Err(Error::Conflict);
        }
        let doc = self.document(id, revision)?;
        let node = find_block(&doc, block).ok_or(Error::Invalid("找不到目标块"))?;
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
        let matching: i64=self.0.query_row(
            "SELECT count(*) FROM source_blocks s JOIN notes n ON n.id=s.note JOIN books b ON b.id=n.book
             WHERE s.block=? AND b.workspace=(SELECT workspace FROM books WHERE id=?)",
            params![block,note.book],|r|r.get(0))?;
        if matching != 1 {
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
        let (card, path, bytes) = quick_segment(block, at);
        tx.execute("INSERT INTO resources(workspace,path,data,edited) SELECT workspace,?,x'',? FROM books WHERE id=?",params![path,bytes,note.book])?;
        tx.commit()?;
        Ok(card)
    }

    pub fn cards(&self, book: i64) -> Result<CardList> {
        let journal = self.journal(book)?;
        let mut result = CardList {
            cards: vec![],
            sets: vec![],
            writable: journal.writable(),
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
        let mut query=self.0.prepare("SELECT n.id,n.title,n.structure FROM notes n JOIN source_blocks s ON s.note=n.id WHERE n.trash=0 AND n.book=? AND s.block=? LIMIT 2")?;
        for (kind, id) in journal.entries.keys() {
            if kind != "card" {
                continue;
            }
            let resolve = || {
                let card = journal.get("card", id)?;
                if card["generationStatus"] != "active" || card["templateID"] != TEMPLATE {
                    return None;
                }
                let source = journal.get("cardSource", card["sourceID"].as_str()?)?;
                let reference = journal.get("cardSourceRef", source["primaryRefID"].as_str()?)?;
                if source["status"] != "active"
                    || reference["entityType"] != "block"
                    || reference["sourceID"] != source["id"]
                {
                    return None;
                }
                Some((
                    reference["entityID"].as_str()?,
                    journal.get("reviewState", id)?,
                ))
            };
            let Some((block, state)) = resolve() else {
                result.skipped += 1;
                continue;
            };
            let mut rows = query.query(params![book, block])?;
            let Some(row) = rows.next()? else { continue };
            let note = row.get(0)?;
            let title = row.get(1)?;
            let raw: String = row.get(2)?;
            let doc: Value =
                serde_json::from_str(raw.trim_start_matches('\u{feff}')).map_err(|_| invalid())?;
            let Some(node) = find_block(&doc, block) else {
                result.skipped += 1;
                continue;
            };
            if rows.next()?.is_some() {
                result.skipped += 1;
                continue;
            }
            let mut content = String::new();
            text(node, &mut content);
            result.cards.push(Card {
                id: id.clone(),
                note,
                title,
                block: block.into(),
                content: content.trim_end().into(),
                state: state["state"].as_str().unwrap_or_default().into(),
                due: state["due"].as_i64().unwrap_or_default(),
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
    let (card, path, data) = quick_segment(block, 1722100000000);
    let (same, other_path, _) = quick_segment(block, 1722100010000);
    assert_eq!(card, same);
    assert_ne!(path, other_path);
    let raw = std::str::from_utf8(&data).unwrap();
    let mut journal = Journal::default();
    journal.segment(raw).unwrap();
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
