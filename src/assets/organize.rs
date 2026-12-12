//! Copy on rename. Both identities remain immutable and readable so undo,
//! restoring deleted notes and importing newer source revisions stay lossless.
use super::{
    AssetUsage,
    rewrite::Links,
    usage::{check_extras, inspect, unescape},
};
use crate::{Error, Result, Store, blocks, ocr_cache::Cache};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

const STALE: Error = Error::Invalid("附件、笔记本或引用已变化，请刷新并重新预览");
const UNSAFE: Error = Error::Invalid("只支持无伴随文件和批注的普通附件，且不能存在重名或路径遮蔽");
const SCOPE: Error = Error::Invalid("请在同一个资源目录内复用，文档私有附件仅限原文档");
const MAX: i64 = 32 << 20;

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields, tag = "kind")]
pub enum AssetChange {
    Rename { id: i64, name: String },
    Reuse { id: i64, target: i64 },
}
#[derive(Debug, Serialize)]
pub struct AssetImpact {
    pub id: i64,
    pub title: String,
    pub revision: i64,
    pub links: usize,
}
#[derive(Debug, Serialize)]
pub struct AssetPreview {
    pub old: String,
    pub new: String,
    pub impacts: Vec<AssetImpact>,
    pub key: String,
    pub token: String,
}
#[derive(Debug, Serialize)]
pub struct DuplicateFile {
    pub id: i64,
    pub path: String,
    pub bytes: i64,
}
struct File<'a> {
    id: i64,
    path: &'a str,
    url: &'a str,
    folder: Option<&'a str>,
    owner: Option<i64>,
    ext: &'a str,
}
fn name_ok(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 180
        && !name.starts_with('.')
        && !name.ends_with('.')
        && name.trim() == name
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || " -_.()（）".contains(c))
}
fn clash(files: &[AssetUsage], url: &str, skip: Option<i64>) -> Result<()> {
    let path = url.to_lowercase();
    for f in files {
        if Some(f.id) == skip {
            continue;
        }
        let other = unescape(&f.path).to_lowercase();
        let key = other
            .split_once("/assets/")
            .map_or_else(|| other.clone(), |(_, name)| format!("assets/{name}"));
        if key == path
            || key.starts_with(&format!("{path}."))
            || path.starts_with(&format!("{key}."))
            || key.starts_with(&format!("{path}/"))
        {
            return Err(UNSAFE);
        }
    }
    Ok(())
}

fn checked<'a>(
    db: &Connection,
    ws: Option<i64>,
    files: &'a [AssetUsage],
    id: i64,
    hash: &mut Sha256,
) -> Result<File<'a>> {
    let f = files
        .iter()
        .find(|a| a.id == id && !matches!(a.status, "archived" | "retained"))
        .ok_or(STALE)?;
    if !(1..=MAX).contains(&f.bytes) {
        return Err(Error::Invalid("整理仅支持非空且不超过 32 MiB 的附件"));
    }
    let (folder, url) = if f.path.starts_with("assets/") {
        (None, f.path.as_str())
    } else {
        let (folder, url) = f.path.split_once('/').ok_or(SCOPE)?;
        if !db
            .prepare("SELECT 1 FROM books WHERE workspace=? AND source_path=?")?
            .exists((ws, folder))?
        {
            return Err(SCOPE);
        }
        (Some(folder), url)
    };
    let (name, ext) = url
        .strip_prefix("assets/")
        .and_then(|s| s.rsplit_once('.'))
        .ok_or(UNSAFE)?;
    if !name_ok(name)
        || !matches!(
            ext.to_ascii_lowercase().as_str(),
            "png"
                | "jpg"
                | "jpeg"
                | "gif"
                | "webp"
                | "bmp"
                | "avif"
                | "pdf"
                | "txt"
                | "docx"
                | "xlsx"
                | "pptx"
                | "zip"
                | "bin"
                | "mp3"
                | "wav"
                | "mp4"
                | "ogg"
                | "oga"
                | "m4a"
                | "aac"
                | "flac"
                | "weba"
                | "webm"
                | "mov"
                | "mkv"
        )
        || url == "assets/android-notification-texts.txt"
    {
        return Err(UNSAFE);
    }
    clash(files, url, Some(id))?;
    let owner = if id < 0 {
        Some(
            db.query_row("SELECT note FROM attachments WHERE id=-?", [id], |r| {
                r.get(0)
            })?,
        )
    } else {
        let version: i64 = db
            .query_row(
                "SELECT coalesce(q.version,0) FROM current_resources r
             LEFT JOIN asset_quarantine q ON q.asset=r.id WHERE r.id=? AND r.edited IS NULL",
                [id],
                |r| r.get(0),
            )
            .optional()?
            .ok_or(UNSAFE)?;
        hash.update(version.to_le_bytes());
        None
    };
    for table in ["pdf_annotations", "ocr_texts"] {
        if db.table_exists(None, table)?
            && db
                .prepare(&format!("SELECT 1 FROM {table} WHERE asset=?"))?
                .exists([id])?
        {
            return Err(UNSAFE);
        }
    }
    let bytes:Option<Option<Vec<u8>>>=db.query_row(
        "SELECT CASE WHEN length(data)<=33554432 THEN data END FROM resources WHERE workspace=? AND path='assets/ocr-texts.json'",[ws],|r|r.get(0)).optional()?;
    if let Some(bytes) = bytes {
        let cache = Cache::parse(&bytes.ok_or(UNSAFE)?)?;
        if cache.contains(url) || folder.is_some_and(|b| cache.contains(&format!("{url}?box={b}")))
        {
            return Err(UNSAFE);
        }
    }
    Ok(File {
        id,
        path: &f.path,
        url,
        folder,
        owner,
        ext,
    })
}

fn active(db: &Connection, book: i64) -> Result<(Option<i64>, Vec<AssetUsage>)> {
    let ws = db
        .query_row("SELECT workspace FROM books WHERE id=?", [book], |r| {
            r.get(0)
        })
        .optional()?
        .ok_or(STALE)?;
    let report = inspect(db, book)?;
    if let Some(reason) = report.incomplete {
        return Err(Error::Invalid(reason));
    }
    Ok((ws, report.files))
}

impl Store {
    /// Hash only repeated lengths. Do not return content digests to the UI.
    pub fn duplicate_assets(&self, book: i64) -> Result<Vec<Vec<DuplicateFile>>> {
        let tx = self.0.unchecked_transaction()?;
        let (_, files) = active(&tx, book)?;
        let mut sizes = BTreeMap::new();
        for f in files.into_iter().filter(|f| {
            (1..=MAX).contains(&f.bytes)
                && !matches!(f.status, "archived" | "retained")
                && !f.path.ends_with(".sya")
                && !f.path.ends_with(".json")
        }) {
            sizes.entry(f.bytes).or_insert_with(Vec::new).push(f);
        }
        let mut groups = Vec::new();
        let mut budget = 1024_i64 << 20;
        for files in sizes.into_values().filter(|f| f.len() > 1) {
            let mut by_hash = BTreeMap::new();
            for f in files {
                budget -= f.bytes;
                if budget < 0 {
                    return Err(Error::Invalid("同尺寸候选总量超过 1 GiB，未返回部分结果"));
                }
                let digest: [u8; 32] = Sha256::digest(self.asset_bytes(f.id)?).into();
                by_hash
                    .entry(digest)
                    .or_insert_with(Vec::new)
                    .push(DuplicateFile {
                        id: f.id,
                        path: f.path,
                        bytes: f.bytes,
                    });
            }
            groups.extend(by_hash.into_values().filter(|g| g.len() > 1));
        }
        if groups.iter().map(Vec::len).sum::<usize>() > 10000 {
            return Err(Error::Invalid("重复文件超过一万项，请按工作空间分批整理"));
        }
        groups.reverse();
        Ok(groups)
    }
    pub fn preview_asset_change(&self, book: i64, change: &AssetChange) -> Result<AssetPreview> {
        let tx = self.0.unchecked_transaction()?;
        let key = if matches!(change, AssetChange::Rename { .. }) {
            crate::notebook::fresh_folder(&tx)?
        } else {
            String::new()
        };
        self.organize(book, change, &key, false)
    }
    pub fn apply_asset_change(
        &self,
        book: i64,
        change: &AssetChange,
        key: &str,
        token: &str,
    ) -> Result<()> {
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        let plan = self.organize(book, change, key, true)?;
        if plan.token != token {
            return Err(STALE);
        }
        tx.commit()?;
        Ok(())
    }
    fn organize(
        &self,
        book: i64,
        change: &AssetChange,
        key: &str,
        apply: bool,
    ) -> Result<AssetPreview> {
        let db = &self.0;
        let (ws, files) = active(db, book)?;
        let mut hash = Sha256::new();
        let id = match change {
            AssetChange::Rename { id, .. } | AssetChange::Reuse { id, .. } => *id,
        };
        let src = checked(db, ws, &files, id, &mut hash)?;
        let data = self.asset_bytes(id)?;
        hash.update(Sha256::digest(&data));
        let (new, target) = match change {
            AssetChange::Rename { name, .. } => {
                if !crate::api::valid(key)
                    || !name_ok(name)
                    || name.len() > 150
                    || name.contains(' ')
                {
                    return Err(Error::Invalid(
                        "请填写不含扩展名和空格的名称，可使用文字、数字、括号、点、横线和下划线，最多 150 字节",
                    ));
                }
                let new = format!("assets/{name}-{key}.{}", src.ext);
                clash(&files, &new, None)?;
                (new, None)
            }
            AssetChange::Reuse { target, .. } => {
                if !key.is_empty() || id == *target {
                    return Err(STALE);
                }
                let dest = checked(db, ws, &files, *target, &mut hash)?;
                if dest.folder != src.folder || dest.owner != src.owner {
                    return Err(SCOPE);
                }
                if !dest.ext.eq_ignore_ascii_case(src.ext) || self.asset_bytes(dest.id)? != data {
                    return Err(Error::Invalid(
                        "只能复用扩展名一致且文件内容逐字节相同的附件",
                    ));
                }
                (dest.url.to_owned(), Some(*target))
            }
        };
        let path = src
            .folder
            .map_or_else(|| new.clone(), |f| format!("{f}/{new}"));
        if let Some(ws) = ws {
            check_extras(db, ws, src.path)?;
        }
        hash.update(
            serde_json::to_vec(&(book, ws, change, key, src.path, &path)).map_err(|_| STALE)?,
        );
        let mut flags = db.prepare(
            "SELECT b.id,coalesce(f.version,0) FROM books b LEFT JOIN book_flags f ON f.book=b.id
             WHERE b.workspace=? OR b.id=? ORDER BY b.id",
        )?;
        let mut rows = flags.query(params![ws, book])?;
        while let Some(r) = rows.next()? {
            for i in 0..2 {
                hash.update(r.get::<_, i64>(i)?.to_le_bytes())
            }
        }
        let now = blocks::stamp(db)?;
        let links = Links {
            old: src.url,
            new: &new,
            folder: src.folder,
            now: &now,
        };
        let mut impacts = Vec::new();
        let mut edited = 0usize;
        // Materialise only ordered integer identities. Never iterate over
        // notes while updating that same cursor.
        let ids = db
            .prepare(
                "SELECT n.id FROM notes n JOIN books b ON b.id=n.book
             WHERE (b.workspace=? OR b.id=?) AND n.trash=0 ORDER BY n.id",
            )?
            .query_map(params![ws, book], |r| r.get::<_, i64>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut doc = db.prepare(
            "SELECT n.revision,n.title,n.structure,
                 CASE WHEN n.structure IS NULL THEN n.body ELSE '' END,b.source_path
             FROM notes n JOIN books b ON b.id=n.book WHERE n.id=?",
        )?;
        for note in ids {
            let (revision, title, structure, body, folder): (
                i64,
                String,
                Option<String>,
                String,
                Option<String>,
            ) = doc.query_row([note], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            })?;
            hash.update(note.to_le_bytes());
            hash.update(revision.to_le_bytes());
            let Some(raw) = structure else {
                if links.possible(&body) {
                    return Err(Error::Invalid("纯文本中存在可能的附件引用，请先处理该引用"));
                }
                continue;
            };
            if let Some((raw, draft, count)) = links.update(&raw)? {
                if src.owner.is_some_and(|owner| owner != note)
                    || src.folder.is_some() && src.folder != folder.as_deref()
                {
                    return Err(SCOPE);
                }
                if title != draft.title {
                    return Err(Error::Invalid("文档标题与源数据不一致，无法安全改写"));
                }
                edited += raw.len();
                if impacts.len() >= 2000 || edited > 128 << 20 {
                    return Err(Error::Invalid("涉及文档过多，已取消本次整理"));
                }
                if apply {
                    self.write_revision(note, revision, draft, Some(raw))?;
                }
                impacts.push(AssetImpact {
                    id: note,
                    title,
                    revision,
                    links: count,
                });
            }
        }
        if impacts.is_empty() {
            return Err(Error::Invalid(
                "没有可更新的在用引用，未引用的公共文件请使用附件回收站",
            ));
        }
        if apply {
            let generated = target.is_none();
            let target = if let Some(dest) = target {
                dest
            } else if let Some(owner) = src.owner {
                db.execute(
                    "INSERT INTO attachments(note,path,data) VALUES(?,?,?)",
                    params![owner, path, data],
                )?;
                -db.last_insert_rowid()
            } else {
                db.execute(
                    "INSERT INTO resources(workspace,path,data) VALUES(?,?,?)",
                    params![ws, path, data],
                )?;
                db.last_insert_rowid()
            };
            db.execute("INSERT INTO asset_promotions(old,target,generated) VALUES(?,?,?) ON CONFLICT(old,target) DO NOTHING",params![src.id,target,generated])?;
        }
        let digest: [u8; 32] = hash.finalize().into();
        Ok(AssetPreview {
            old: src.path.into(),
            new: path,
            impacts,
            key: key.into(),
            token: base64::Engine::encode(&base64::engine::general_purpose::STANDARD, digest),
        })
    }
}
