//! In-memory PDF pages, native .sya annotations and document citations.
//! Neither the imported PDF nor its original companion file is rewritten.
mod impact;
mod mark;
mod render;
use crate::{Error, Result, Store, blocks, siyuan};
pub use impact::Impact;
pub use mark::Selection;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{json, value::RawValue};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

pub(crate) fn init(db: &Connection) -> Result<()> {
    // Signed key is the same as Store::assets: resource or -attachment.
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS pdf_annotations(
        asset INTEGER PRIMARY KEY CHECK(asset<>0), payload BLOB NOT NULL);
        CREATE TRIGGER IF NOT EXISTS pdf_resource_delete AFTER DELETE ON resources BEGIN
            DELETE FROM pdf_annotations WHERE asset=old.id;
        END;
        CREATE TRIGGER IF NOT EXISTS pdf_attachment_delete AFTER DELETE ON attachments BEGIN
            DELETE FROM pdf_annotations WHERE asset=-old.id;
        END;",
    )?;
    Ok(())
}
// A v6 backup opened read-only can predate this optional table. Keep it
// exportable without creating or migrating anything on the user's disk.
pub(crate) fn select<'a>(db: &'a Connection, sql: &str) -> Result<rusqlite::Statement<'a>> {
    if db.table_exists(None, "pdf_annotations")? {
        return Ok(db.prepare(sql)?);
    }
    Ok(db.prepare(&format!(
        "WITH pdf_annotations(asset,payload) AS (SELECT NULL,NULL WHERE 0) {sql}"
    ))?)
}
const MAX_BYTES: usize = 4 * 1024 * 1024;
type Rect = [f64; 4];
type Entries = BTreeMap<String, Box<RawValue>>;
#[derive(Deserialize)]
struct NativePage {
    index: u32,
    positions: Vec<Rect>,
}
#[derive(Deserialize)]
struct Native {
    pages: Vec<NativePage>,
    #[serde(default)]
    content: String,
    #[serde(default)]
    color: String,
    #[serde(default, rename = "type")]
    kind: String,
    #[serde(default, rename = "mode")]
    mode: String,
    #[serde(default, rename = "ids")]
    ids: Option<Vec<String>>,
}

#[derive(Serialize)]
pub struct Annotation {
    pub id: String,
    pub content: String,
    pub pages: Vec<u32>,
    pub rects: Vec<Rect>,
    pub color: u8,
    pub border: bool,
    pub area: bool,
    pub fixed_label: bool,
    pub editable: bool,
    pub related: usize,
}

#[derive(Serialize)]
pub struct Page {
    pub page: u32,
    pub count: u32,
    pub version: String,
    pub image: render::Image,
    pub annotations: Vec<Annotation>,
    pub warning: Option<String>,
}

pub struct Input {
    note: i64,
    asset: i64,
    revision: i64,
    path: String,
    version: String,
    bytes: Vec<u8>,
    raw: Vec<u8>,
}
fn bad() -> Error {
    Error::Invalid("批注文件格式不受支持或超过限制，已禁用编辑，原文件保持不变")
}
fn valid_id(id: &str) -> bool {
    id.len() == 22
        && id.as_bytes()[..14].iter().all(u8::is_ascii_digit)
        && id.as_bytes()[14] == b'-'
        && id.as_bytes()[15..]
            .iter()
            .all(|b| b.is_ascii_digit() || b.is_ascii_lowercase())
}
pub(crate) fn valid_reference(dest: &str) -> bool {
    let Some(path) = dest
        .split(['?', '#'])
        .next()
        .and_then(|s| s.strip_prefix("assets/"))
    else {
        return false;
    };
    let Some((pdf, id)) = path.rsplit_once('/') else {
        return false;
    };
    let normalized = pdf.to_ascii_lowercase().replace("%2e", ".");
    valid_id(id)
        && normalized.ends_with(".pdf")
        && !normalized.contains("%2f")
        && !normalized.contains("%5c")
        && !normalized.contains('\\')
        && !normalized
            .split('/')
            .any(|part| matches!(part, "" | "." | ".."))
        && !dest.chars().any(char::is_control)
}
fn palette(n: u8) -> String {
    format!("var(--b3-pdf-background{n})")
}
fn entries(bytes: &[u8]) -> Result<(Entries, BTreeMap<String, Native>)> {
    if bytes.len() > MAX_BYTES {
        return Err(bad());
    }
    let text = std::str::from_utf8(bytes).map_err(|_| bad())?;
    crate::unique_json::check(text).map_err(|_| bad())?;
    let entries: Entries = serde_json::from_str(text).map_err(|_| bad())?;
    if entries.len() > 4096 {
        return Err(bad());
    }
    let mut parsed = BTreeMap::new();
    let mut total = 0;
    for (id, raw) in &entries {
        let n: Native = serde_json::from_str(raw.get()).map_err(|_| bad())?;
        if !valid_id(id) || n.pages.is_empty() || n.pages.len() > 128 || n.content.len() > 65536 {
            return Err(bad());
        }
        for p in &n.pages {
            total += p.positions.len();
            if p.index >= 100_000
                || p.positions.is_empty()
                || total > 50000
                || p.positions
                    .iter()
                    .flatten()
                    .any(|x| !x.is_finite() || x.abs() > 1e7)
            {
                return Err(bad());
            }
        }
        parsed.insert(id.clone(), n);
    }
    Ok((entries, parsed))
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Edit {
    /// Rectangles are normalized viewport coordinates, never PDF points.
    Add {
        page: u32,
        rects: Vec<Rect>,
        text: String,
        area: bool,
        color: u8,
        note: Option<String>,
    },
    Mark {
        pages: Vec<Selection>,
        text: String,
        area: bool,
        border: bool,
        color: u8,
        note: Option<String>,
    },
    Update {
        annotation: String,
        text: Option<String>,
        color: Option<u8>,
        border: Option<bool>,
        region: Option<Selection>,
        note: Option<String>,
    },
    RemoveConfirmed {
        annotation: String,
        token: String,
    },
    Cite {
        annotation: String,
        note: String,
    },
    Remove {
        annotation: String,
    },
}
pub struct Change {
    input: Input,
    entries: Entries,
    operation: Operation,
}
enum Operation {
    Add {
        data: Box<RawValue>,
        content: String,
        note: Option<String>,
    },
    Cite {
        id: String,
        content: String,
        note: String,
    },
    Update {
        id: String,
        data: Box<RawValue>,
        content: String,
        note: Option<String>,
    },
    Remove(String, Option<String>),
}
#[derive(Serialize)]
pub struct Saved {
    pub annotation: String,
    pub revision: Option<i64>,
}
impl Input {
    pub fn render(&self, page: u32, focus: Option<&str>) -> Result<Page> {
        let (parsed, warning) = match entries(&self.raw) {
            Ok((_, parsed)) => (parsed, None),
            Err(err) => (BTreeMap::new(), Some(err.to_string())),
        };
        let page = focus
            .and_then(|id| parsed.get(id))
            .map_or(page, |n| n.pages[0].index + 1);
        let geometry = render::info(&self.bytes, page)?;
        let image = render::image(&self.bytes, page, geometry)?;
        let mut annotations = parsed
            .into_iter()
            .map(|(id, n)| Annotation {
                id,
                content: siyuan::decode_entities(&n.content),
                pages: n.pages.iter().map(|p| p.index + 1).collect(),
                rects: n
                    .pages
                    .iter()
                    .filter(|p| p.index + 1 == page)
                    .flat_map(|p| &p.positions)
                    .filter_map(|r| geometry.visible(*r))
                    .collect(),
                color: (1..=7).find(|i| n.color == palette(*i)).unwrap_or(1),
                border: n.kind == "border",
                area: n.area(),
                fixed_label: n.thumbnail(),
                editable: n.editable(),
                related: n.ids.as_ref().map_or(0, Vec::len),
            })
            .collect::<Vec<_>>();
        annotations.sort_by_key(|n| n.pages[0]);
        Ok(Page {
            page,
            count: geometry.count,
            version: self.version.clone(),
            image,
            annotations,
            warning,
        })
    }

    // Geometry comes from the same immutable PDF as the rendered frame. This
    // slow step runs outside the SQLite mutex; commit re-checks the snapshot.
    pub fn prepare(self, version: &str, edit: Edit) -> Result<Change> {
        if self.version != version {
            return Err(stale());
        }
        let (entries, parsed) = entries(&self.raw)?;
        let operation = match edit {
            Edit::Add {
                page,
                rects,
                text,
                area,
                color,
                note,
            } => self.mark(
                vec![Selection { page, rects }],
                text,
                area,
                area,
                color,
                note,
            )?,
            Edit::Mark {
                pages,
                text,
                area,
                border,
                color,
                note,
            } => self.mark(pages, text, area, border, color, note)?,
            Edit::Update {
                annotation,
                text,
                color,
                border,
                region,
                note,
            } => {
                let native = parsed.get(&annotation).ok_or_else(stale)?;
                let raw = entries.get(&annotation).ok_or_else(stale)?;
                let (data, content) =
                    native.update(raw, &self.bytes, text, color, border, region)?;
                Operation::Update {
                    id: annotation,
                    data,
                    content,
                    note,
                }
            }
            Edit::RemoveConfirmed { annotation, token } => {
                if !parsed.contains_key(&annotation) {
                    return Err(stale());
                }
                Operation::Remove(annotation, Some(token))
            }
            Edit::Cite { annotation, note } => {
                let n = parsed.get(&annotation).ok_or_else(stale)?;
                Operation::Cite {
                    id: annotation,
                    content: siyuan::decode_entities(&n.content),
                    note,
                }
            }
            Edit::Remove { annotation } => {
                if !parsed.contains_key(&annotation) {
                    return Err(stale());
                }
                Operation::Remove(annotation, None)
            }
        };
        Ok(Change {
            input: self,
            entries,
            operation,
        })
    }
}
fn stale() -> Error {
    Error::Invalid("PDF 或批注已更改，请保留草稿后重新打开")
}
impl Store {
    pub fn pdf_input(&self, id: i64, revision: i64, asset: i64) -> Result<Input> {
        let current: i64 = self.0.query_row(
            "SELECT revision FROM notes WHERE id=? AND trash=0",
            [id],
            |r| r.get(0),
        )?;
        if current != revision {
            return Err(Error::Conflict);
        }
        let assets = self.assets(id)?;
        let file = assets.iter().find(|f| f.id == asset).ok_or_else(stale)?;
        if !file.path.to_ascii_lowercase().ends_with(".pdf")
            || assets.iter().find(|a| a.path == file.path).map(|a| a.id) != Some(asset)
        {
            return Err(Error::Invalid("只能读取当前文档可见的 PDF"));
        }
        let bytes = self.asset_bytes(asset)?;
        if !bytes.starts_with(b"%PDF-") {
            return Err(Error::Invalid("附件不是受支持的 PDF"));
        }
        // Resolve the companion by exact physical path. A global .sya with
        // the same basename must never be applied to a notebook-local PDF.
        let raw: Vec<u8> = select(
            &self.0,
            "SELECT coalesce((SELECT payload FROM pdf_annotations WHERE asset=?1),
                (SELECT CASE WHEN length(s.data)<=4194304 THEN s.data ELSE X'' END
                 FROM resources p JOIN resources s ON s.workspace=p.workspace AND s.path=p.path||'.sya'
                 WHERE p.id=?1),X'7B7D')",
        )?.query_row([asset],|r|r.get(0))?;
        let mut hash = Sha256::new();
        hash.update(id.to_le_bytes());
        hash.update(asset.to_le_bytes());
        hash.update(file.path.as_bytes());
        hash.update(Sha256::digest(&bytes));
        hash.update(&raw);
        let version = base64::engine::Engine::encode(
            &base64::engine::general_purpose::STANDARD,
            hash.finalize(),
        );
        Ok(Input {
            note: id,
            asset,
            revision,
            path: file.path.clone(),
            version,
            bytes,
            raw,
        })
    }
    pub fn pdf_commit(&self, change: Change) -> Result<Saved> {
        let Change {
            input,
            mut entries,
            operation,
        } = change;
        drop(input.bytes);
        drop(input.raw);
        let tx = self.0.unchecked_transaction()?;
        let current = self.pdf_input(input.note, input.revision, input.asset)?;
        if current.version != input.version {
            return Err(stale());
        }
        let now = blocks::stamp(&tx)?;
        let (annotation, citation, modified) = match operation {
            Operation::Add {
                data,
                content,
                note,
            } => {
                let id = blocks::new_id(&tx, &now)?;
                if entries.insert(id.clone(), data).is_some() {
                    return Err(stale());
                }
                (id, note.map(|s| (content, s)), true)
            }
            Operation::Cite { id, content, note } => (id, Some((content, note)), false),
            Operation::Update {
                id,
                data,
                content,
                note,
            } => {
                if entries.insert(id.clone(), data).is_none() {
                    return Err(stale());
                }
                (id, note.map(|s| (content, s)), true)
            }
            Operation::Remove(id, token) => {
                let impact = self.impact(&current, &id)?;
                if token
                    .as_ref()
                    .map_or(impact.affected(), |token| token != &impact.token)
                {
                    return Err(Error::Invalid(
                        "此批注存在引用，或引用情况已变化，请重新检查后确认删除",
                    ));
                }
                entries.remove(&id);
                (id, None, true)
            }
        };
        if modified {
            let payload = serde_json::to_vec(&entries).map_err(|_| bad())?;
            // Never create a sidecar we cannot reopen.
            self::entries(&payload)?;
            tx.execute(
                "INSERT INTO pdf_annotations(asset,payload) VALUES(?,?)
                ON CONFLICT(asset) DO UPDATE SET payload=excluded.payload",
                params![input.asset, payload],
            )?;
        }
        let revision = if let Some((content, note)) = citation {
            if note.len() > 16384
                || note.contains('\0')
                || input
                    .path
                    .contains(['<', '>', '"', '?', '#', '\\', '\r', '\n'])
            {
                return Err(Error::Invalid("备注过长或 PDF 路径无法安全引用"));
            }
            let mut doc = self.document(input.note, input.revision)?;
            let mut block = blocks::paragraph(&tx, &now, "")?;
            let label = content.split_whitespace().collect::<Vec<_>>().join(" ");
            let label = if label.is_empty() {
                "PDF 批注"
            } else {
                &label
            };
            // SiYuan resolves ?box= before global assets. Qualify native
            // notebook attachments so a same-name global PDF cannot shadow
            // their annotations. Private document assets follow a move.
            let origin: Option<String> = tx
                .query_row(
                    "SELECT b.source_path FROM notes n JOIN books b ON n.book=b.id
                 WHERE n.id=? AND EXISTS (SELECT 1 FROM resources r WHERE r.id=?
                 AND r.path=b.source_path||'/'||?)",
                    params![input.note, input.asset, input.path],
                    |row| row.get(0),
                )
                .optional()?;
            let suffix = origin
                .filter(|name| valid_id(name))
                .map(|name| format!("?box={name}"))
                .unwrap_or_default();
            let reference = format!("{}/{annotation}{suffix}", input.path);
            if !valid_reference(&reference) {
                return Err(Error::Invalid("PDF 路径无法安全引用"));
            }
            let mut children = vec![
                json!({"Type":"NodeTextMark","TextMarkType":"file-annotation-ref",
                "TextMarkFileAnnotationRefID":reference,
                "TextMarkTextContent":siyuan::encode_mark(label)}),
            ];
            if !note.trim().is_empty() {
                children.push(json!({"Type":"NodeText","Data":format!("　{}",note.trim())}))
            }
            block["Children"] = json!(children);
            blocks::touch(&mut doc, &now)?;
            doc["Children"]
                .as_array_mut()
                .ok_or(Error::Invalid("文档缺少块列表"))?
                .push(block);
            let raw = serde_json::to_string(&doc).map_err(|_| bad())?;
            let (_, draft) = siyuan::parse(&raw)?;
            Some(self.write_revision(input.note, input.revision, draft, Some(raw))?)
        } else {
            None
        };
        tx.commit()?;
        Ok(Saved {
            annotation,
            revision,
        })
    }
}
