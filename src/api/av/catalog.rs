//! A storage file is not an access grant. Require an active carrier in its
//! own workspace and a unique target for each bound (non-detached) row.
use super::{INVALID, LIMIT, UNAVAILABLE, rows, schema, text};
use crate::{
    Error, Result,
    api::{
        load,
        order::{children, id},
        valid,
    },
};
use rusqlite::Connection;
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};

const AMBIGUOUS: Error = Error::Invalid("数据库或载体 ID 不唯一");
#[derive(Debug)]
pub(super) struct Carrier {
    pub id: String,
    pub workspace: i64,
    pub book: String,
    pub view: String,
}
impl Carrier {
    pub fn path(&self, db: &Connection) -> Result<String> {
        let doc = load(db, &self.id)?.ok_or(UNAVAILABLE)?;
        if doc.book != self.book {
            return Err(AMBIGUOUS);
        }
        Ok(doc.book_name.clone() + &doc.path(db, true)?)
    }
}

#[derive(Default)]
pub(super) struct Catalog {
    pub entries: BTreeMap<String, Vec<Carrier>>,
}

pub(super) struct Database<'a> {
    pub doc: Value,
    pub carriers: &'a [Carrier],
    pub revision: i64,
    pub file: i64,
}

impl Catalog {
    pub fn read(db: &Connection) -> Result<Self> {
        let mut out = Self::default();
        let mut stmt = db.prepare_cached(
            "SELECT b.workspace,b.source_path,n.structure FROM notes n
             JOIN books b ON n.book=b.id WHERE n.trash=0 AND b.workspace IS NOT NULL
             AND b.source_path IS NOT NULL AND instr(n.structure,'AttributeViewID')>0 ORDER BY n.id",
        )?;
        let mut docs = stmt.query([])?;
        let mut budget = 128usize << 20;
        let mut count = 0;
        while let Some(row) = docs.next()? {
            let raw = row.get_ref(2)?.as_str().map_err(|_| INVALID)?;
            budget = budget.checked_sub(raw.len()).ok_or(LIMIT)?;
            let root: Value =
                serde_json::from_str(raw.trim_start_matches('\u{feff}')).map_err(|_| INVALID)?;
            let mut stack = vec![&root];
            while let Some(node) = stack.pop() {
                if node["Type"] == "NodeAttributeView" {
                    let av = text(&node["AttributeViewID"]);
                    if !valid(av) || !valid(id(node)) {
                        continue;
                    }
                    count += 1;
                    if count > 10000 {
                        return Err(LIMIT);
                    }
                    out.entries.entry(av.into()).or_default().push(Carrier {
                        workspace: row.get(0)?,
                        book: row.get(1)?,
                        id: id(node).into(),
                        view: text(&node["Properties"]["custom-sy-av-view"]).into(),
                    });
                } else {
                    stack.extend(children(node).iter().rev())
                }
            }
        }
        Ok(out)
    }

    pub fn locate(&self, block: &str) -> Result<Option<&str>> {
        let mut hits = self
            .entries
            .iter()
            .filter(|(_, carriers)| carriers.iter().any(|c| c.id == block));
        let first = hits.next().map(|(key, _)| key.as_str());
        if hits.next().is_some() {
            return Err(AMBIGUOUS);
        }
        Ok(first)
    }

    // One unavailable bound block must not suppress other databases in
    // search. Still reject ambiguous identities, corruption and limits.
    pub fn visible<'a>(
        &'a self,
        db: &Connection,
        key: &str,
        budget: &mut usize,
    ) -> Result<Option<Database<'a>>> {
        match self.get(db, key, budget) {
            Err(Error::Invalid(super::MISSING_AV)) => Ok(None),
            result => result,
        }
    }

    pub fn get<'a>(
        &'a self,
        db: &Connection,
        key: &str,
        budget: &mut usize,
    ) -> Result<Option<Database<'a>>> {
        self.load(db, key, budget, false)
    }

    pub fn for_render<'a>(
        &'a self,
        db: &Connection,
        key: &str,
        budget: &mut usize,
    ) -> Result<Option<Database<'a>>> {
        self.load(db, key, budget, true)
    }

    fn load<'a>(
        &'a self,
        db: &Connection,
        key: &str,
        budget: &mut usize,
        render: bool,
    ) -> Result<Option<Database<'a>>> {
        let Some(carriers) = self.entries.get(key) else {
            return Ok(None);
        };
        let workspace = carriers[0].workspace;
        let mut seen = HashSet::new();
        if carriers
            .iter()
            .any(|c| c.workspace != workspace || !seen.insert(&c.id))
        {
            return Err(AMBIGUOUS);
        }
        let path = format!("storage/av/{key}.json");
        let mut stmt = db.prepare_cached(
            "SELECT path,revision,coalesce(edited,data),id FROM accessible_resources
            WHERE workspace=?1 AND (path=?2 OR path IN
             (SELECT b.source_path||'/'||?2 FROM books b WHERE b.workspace=?1))",
        )?;
        let mut files = stmt.query((workspace, &path))?;
        let mut file = None;
        while let Some(row) = files.next()? {
            let name = row.get_ref(0)?.as_str().map_err(|_| INVALID)?;
            if name != path
                && !carriers
                    .iter()
                    .any(|c| name == format!("{}/{path}", c.book))
            {
                continue;
            }
            if file.is_some() {
                return Err(AMBIGUOUS);
            }
            let bytes = row.get_ref(2)?.as_blob().map_err(|_| INVALID)?;
            *budget = budget.checked_sub(bytes.len()).ok_or(LIMIT)?;
            if bytes.len() > 16 << 20 {
                return Err(LIMIT);
            }
            let raw = std::str::from_utf8(bytes)
                .map_err(|_| INVALID)?
                .trim_start_matches('\u{feff}');
            crate::unique_json::check(raw)?;
            let mut data: Value = serde_json::from_str(raw).map_err(|_| INVALID)?;
            if data["id"] != key || !matches!(data["spec"].as_i64(), Some(1..=17)) {
                return Err(INVALID);
            }
            crate::av::validate_addresses(&data)?;
            if render {
                super::render::upgrade(&mut data)?;
            }
            let doc = schema::response(data)?;
            let result = Database {
                doc,
                carriers,
                revision: row.get(1)?,
                file: row.get(3)?,
            };
            result.check(db)?;
            file = Some(result);
        }
        Ok(file)
    }
}

impl Database<'_> {
    pub fn fields(&self) -> &[Value] {
        rows(&self.doc["keyValues"])
    }
    pub fn views(&self) -> &[Value] {
        rows(&self.doc["views"])
    }
    pub fn primary(&self) -> Result<&Value> {
        let mut keys = self
            .fields()
            .iter()
            .filter(|kv| kv["key"]["type"] == "block");
        let first = keys.next().ok_or(INVALID)?;
        if keys.next().is_some() {
            return Err(INVALID);
        }
        Ok(first)
    }
    pub fn current(&self, block: &str, view: &str) -> Result<&Value> {
        let carrier = if block.is_empty() {
            None
        } else {
            Some(
                self.carriers
                    .iter()
                    .find(|c| c.id == block)
                    .ok_or(UNAVAILABLE)?,
            )
        };
        let key = if !view.is_empty() {
            view
        } else {
            carrier.map_or("", |c| c.view.as_str())
        };
        if key.is_empty() {
            return self.views().first().ok_or(UNAVAILABLE);
        }
        self.views()
            .iter()
            .find(|v| v["id"] == key)
            .ok_or(UNAVAILABLE)
    }
    pub fn name(&self) -> &str {
        let name = text(&self.doc["name"]);
        if name.is_empty() { "Untitled" } else { name }
    }
    pub fn mirrors(&self) -> Vec<&str> {
        self.carriers.iter().map(|c| c.id.as_str()).collect()
    }
    fn check(&self, db: &Connection) -> Result<()> {
        if self.fields().len() > 4096 || self.views().len() > 4096 {
            return Err(LIMIT);
        }
        let mut seen = HashSet::new();
        for view in self.views() {
            let key = text(&view["id"]);
            if key.is_empty() || key.len() > 256 || !seen.insert(key) {
                return Err(INVALID);
            }
        }
        let mut cell_ids = HashSet::new();
        for field in self.fields() {
            if text(&field["key"]["id"]).len() > 256 {
                return Err(LIMIT);
            }
            for value in rows(&field["values"]) {
                // Materialized cross-database contents can survive removal
                // or closure of the originating notebook. Never forward a
                // cached copy as if it were a newly authorized row.
                if !rows(&value["relation"]["contents"]).is_empty()
                    || !rows(&value["rollup"]["contents"]).is_empty()
                {
                    return Err(UNAVAILABLE);
                }
                let id = text(&value["id"]);
                if text(&value["blockID"]).len() > 256 || id.len() > 256 {
                    return Err(LIMIT);
                }
                if !id.is_empty() && !cell_ids.insert(id) {
                    return Err(INVALID);
                }
            }
        }
        let mut stmt = db.prepare_cached(
            "SELECT count(*) FROM source_blocks s JOIN notes n ON s.note=n.id
             JOIN books b ON n.book=b.id WHERE s.block=? AND n.trash=0 AND b.workspace=?",
        )?;
        let workspace = self.carriers[0].workspace;
        let mut check = |block: &str| -> Result<()> {
            if !valid(block) {
                return Err(UNAVAILABLE);
            }
            match stmt.query_row((block, workspace), |r| r.get::<_, usize>(0))? {
                1 => Ok(()),
                0 => Err(UNAVAILABLE),
                _ => Err(AMBIGUOUS),
            }
        };
        for carrier in self.carriers {
            check(&carrier.id)?
        }
        let mut bindings = HashSet::new();
        for value in rows(&self.primary()?["values"]) {
            if !value["block"].is_object() {
                return Err(INVALID);
            }
            let block = text(&value["block"]["id"]);
            if !block.is_empty() && !bindings.insert(block) {
                return Err(INVALID);
            }
            if value["isDetached"] != true {
                check(text(&value["block"]["id"]))?
            }
        }
        Ok(())
    }
}
