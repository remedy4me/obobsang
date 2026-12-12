//! Image OCR is separate from note text and from the imported snapshot.
//! Bind a result to its physical image, and merge edits into a new native
//! cache only on current-workspace export.
use crate::{
    Error, Result, Store,
    ocr_cache::{Cache, MAX_CACHE},
    ocr_links,
};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::Serialize;

const FILE: &str = "assets/ocr-texts.json";
const MAX_TEXT: usize = 256 * 1024;

#[derive(Debug, Serialize)]
pub struct ImageText {
    pub path: String,
    pub text: String,
    pub version: String,
    pub portable: bool,
}

pub(crate) fn init(db: &Connection) -> Result<()> {
    ocr_links::init(db)?;
    db.execute_batch(include_str!("ocr.sql"))?;
    if db.execute(
        "INSERT OR IGNORE INTO migrations(name) VALUES('ocr-cache-v1')",
        [],
    )? != 0
    {
        let mut q = db.prepare("SELECT workspace FROM resources WHERE path=?")?;
        for ws in q.query_map([FILE], |r| r.get(0))? {
            index_workspace(db, ws?)?;
        }
    }
    Ok(())
}

fn key(path: &str) -> Option<String> {
    if path.contains(['?', '#']) {
        return None;
    }
    if path.starts_with("assets/") {
        return Some(path.to_owned());
    }
    let (folder, asset) = path.split_once('/')?;
    // SiYuan has no document component in OCRAssetKey. Private images
    // retain their own local record and cannot shadow a notebook key.
    if !asset.starts_with("assets/")
        || folder.is_empty()
        || !folder
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._~".contains(&b))
    {
        return None;
    }
    Some(format!("{asset}?box={folder}"))
}

fn cache(db: &Connection, workspace: i64) -> Result<Option<Cache>> {
    let raw: Option<Option<Vec<u8>>> = db.query_row(
        "SELECT CASE WHEN length(data)<=? THEN data END FROM resources WHERE workspace=? AND path=?",
        params![MAX_CACHE,workspace,FILE],|r|r.get(0)).optional()?;
    raw.map(|raw| Cache::parse(&raw.ok_or(Error::Invalid("图片文字缓存超过 32 MiB"))?))
        .transpose()
}

pub(crate) fn index_workspace(db: &Connection, workspace: i64) -> Result<()> {
    let cache = match cache(db, workspace) {
        Ok(Some(cache)) => cache,
        // A damaged optional cache must not prevent a byte-exact snapshot.
        Ok(None) | Err(Error::Invalid(_)) => return Ok(()),
        Err(e) => return Err(e),
    };
    let mut q = db.prepare(
        "SELECT id,path FROM resources WHERE workspace=? AND instr('/'||path,'/assets/')>0",
    )?;
    let mut rows = q.query([workspace])?;
    let mut insert =
        db.prepare("INSERT OR IGNORE INTO ocr_texts(asset,text,modified) VALUES(?,?,0)")?;
    while let Some(row) = rows.next()? {
        let path: String = row.get(1)?;
        if let Some(reference) = key(&path)
            && let Some(text) = cache.get(&reference)
            && text.len() <= MAX_TEXT
            && !text.contains('\0')
        {
            insert.execute(params![row.get::<_, i64>(0)?, text])?;
        }
    }
    ocr_links::refresh(db)
}

struct Target {
    path: String,
    workspace: Option<i64>,
    book: i64,
    portable: bool,
}

fn target(db: &Connection, id: i64, asset: i64) -> Result<Target> {
    let (path, workspace, book): (String, Option<i64>, i64) = db.query_row(
        "SELECT CASE WHEN l.asset<0 THEN b.source_path||'/'||a.path ELSE r.path END,b.workspace,b.id
         FROM visible_ocr l JOIN notes n ON n.id=l.note JOIN books b ON b.id=n.book
         LEFT JOIN attachments a ON a.id=-l.asset AND a.note=n.id
         LEFT JOIN current_resources r ON r.id=l.asset AND r.workspace=b.workspace
         WHERE l.note=? AND l.asset=? AND n.trash=0 AND (r.id IS NOT NULL OR a.id IS NOT NULL) LIMIT 1",
        [id,asset], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    ).optional()?.ok_or(Error::Invalid("图片已移除或已不属于当前笔记"))?;
    let portable = key(&path).is_some();
    Ok(Target {
        path,
        workspace,
        portable,
        book,
    })
}

fn info(db: &Connection, asset: i64, target: &Target) -> Result<ImageText> {
    let (text, version) = db
        .query_row(
            "SELECT text,version FROM ocr_texts WHERE asset=?",
            [asset],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .unwrap_or_else(|| (String::new(), format!("{asset}:0")));
    Ok(ImageText {
        path: target.path.clone(),
        text,
        version,
        portable: target.portable,
    })
}

impl Store {
    pub(crate) fn prepare_ocr_search(&self) -> Result<bool> {
        // Old profiles may also be opened by the read-only CLI. Never run
        // migrations or use an out-of-date mapping from that connection.
        let ro = self.0.is_readonly("main")?;
        if ro
            && !self
                .0
                .prepare("SELECT 1 FROM sqlite_schema WHERE name='ocr_texts' AND type='table'")?
                .exists([])?
        {
            return Ok(false);
        }
        if !self
            .0
            .prepare("SELECT 1 FROM ocr_texts LIMIT 1")?
            .exists([])?
        {
            return Ok(false);
        }
        if !ro {
            if self.0.is_autocommit() {
                let tx = self.0.unchecked_transaction()?;
                ocr_links::refresh(&tx)?;
                tx.commit()?;
            } else {
                ocr_links::refresh(&self.0)?;
            }
        }
        Ok(true)
    }

    pub fn ocr_get(&self, id: i64, asset: i64) -> Result<ImageText> {
        let tx = self.0.unchecked_transaction()?;
        if !self.0.is_readonly("main")? {
            ocr_links::refresh(&tx)?;
        }
        let result = info(&tx, asset, &target(&tx, id, asset)?)?;
        tx.commit()?;
        Ok(result)
    }

    pub fn ocr_image(&self, id: i64, asset: i64) -> Result<Vec<u8>> {
        let tx = self.0.unchecked_transaction()?;
        ocr_links::refresh(&tx)?;
        target(&tx, id, asset)?;
        let bytes = tx
            .query_row(
                "SELECT data FROM resources WHERE id=?1 AND length(data)<=2000000
            UNION ALL SELECT data FROM attachments WHERE id=-?1 AND length(data)<=2000000",
                [asset],
                |r| r.get(0),
            )
            .optional()?
            .ok_or(Error::Invalid("识别仅支持 2 MB 以内的图片"))?;
        tx.commit()?;
        Ok(bytes)
    }

    pub fn ocr_save(&self, id: i64, asset: i64, version: &str, text: &str) -> Result<()> {
        if text.len() > MAX_TEXT || text.contains('\0') {
            return Err(Error::Invalid("图片文字过长或含有空字符"));
        }
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        ocr_links::refresh(&tx)?;
        let target = target(&tx, id, asset)?;
        let prior = info(&tx, asset, &target)?;
        if prior.version != version {
            return Err(Error::Conflict);
        }
        if prior.text != text {
            tx.execute(
                "INSERT INTO ocr_texts(asset,text,modified) VALUES(?,?,1)
                 ON CONFLICT(asset) DO UPDATE SET text=excluded.text,version=hex(randomblob(16)),modified=1",
                 params![asset,text],
            )?;
            // Validate the combined cache while we can still roll back.
            // Several individually valid changes can exceed its limit.
            if target.portable {
                export(&tx, target.workspace, target.book)?;
            }
        }
        tx.commit()?;
        Ok(())
    }
}

/// Return None to let the ordinary exporter copy the imported file exactly.
pub(crate) fn export(
    db: &Connection,
    workspace: Option<i64>,
    book: i64,
) -> Result<Option<Vec<u8>>> {
    if !db
        .prepare("SELECT 1 FROM ocr_texts WHERE modified=1 LIMIT 1")?
        .exists([])?
    {
        return Ok(None);
    }
    ocr_links::refresh(db)?;
    let mut query = db.prepare(
        "SELECT r.path,o.text,o.asset FROM ocr_texts o JOIN resources r ON r.id=o.asset
         WHERE o.modified=1 AND r.workspace=?1
         UNION ALL
         SELECT b.source_path||'/'||a.path,o.text,o.asset FROM ocr_texts o JOIN attachments a ON a.id=-o.asset
         JOIN main.notes n ON a.note=n.id JOIN available_books b ON b.id=n.book
         WHERE o.modified=1 AND n.trash=0 AND EXISTS(SELECT 1 FROM visible_ocr l WHERE l.note=n.id AND l.asset=o.asset)
         AND (b.workspace=?1 OR (?1 IS NULL AND n.book=?2))")?;
    let mut rows = query.query(params![workspace, book])?;
    let mut output: Option<Cache> = None;
    while let Some(row) = rows.next()? {
        let Some(reference) = key(&row.get::<_, String>(0)?) else {
            continue;
        };
        if output.is_none() {
            output = Some(
                workspace
                    .map(|ws| cache(db, ws))
                    .transpose()?
                    .flatten()
                    .unwrap_or_default(),
            );
        }
        if let Some(entries) = &mut output {
            if row.get::<_, i64>(2)? < 0 && entries.contains(&reference) {
                return Err(Error::Invalid("原始缓存包含同名图片，不能覆盖"));
            }
            if entries
                .get(&reference)
                .is_some_and(|v| v.len() > MAX_TEXT || v.contains('\0'))
            {
                return Err(Error::Invalid("原始图片文字无法完整显示，已禁止覆盖"));
            }
            entries.set(
                &reference,
                row.get_ref(1)?
                    .as_str()
                    .map_err(|_| Error::Invalid("图片文字编码无效"))?,
            )?;
        }
    }
    output.map(|c| c.encode()).transpose()
}
