//! Pull existing documents from an explicitly chosen, previously imported workspace.
//! Source documents and resources are immutable. Only accepted revisions get a new head.
use crate::{
    Error, Result, Store, check, siyuan,
    workspace::{children, config, directory, read},
};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Read,
    path::{Path, PathBuf},
};

type Hash = [u8; 32];
const LIMIT: u64 = 32 * 1024 * 1024;
const STALE: Error = Error::Invalid("预览后源目录或本地数据已变化，请重新预览");

pub(crate) fn init(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS sync_roots (
            workspace INTEGER PRIMARY KEY REFERENCES workspaces(id), root_hash BLOB NOT NULL
         );
         CREATE TABLE IF NOT EXISTS sync_heads (
            note INTEGER PRIMARY KEY REFERENCES notes(id), revision INTEGER NOT NULL, digest BLOB NOT NULL
         );"
    )?;
    Ok(())
}

fn root_hash(root: &Path) -> Result<Hash> {
    Ok(Sha256::digest(root.canonicalize()?.as_os_str().as_encoded_bytes()).into())
}

pub(crate) fn record_source(db: &Connection, workspace: i64, root: &Path) -> Result<()> {
    db.execute(
        "INSERT INTO sync_roots(workspace,root_hash) VALUES(?,?)",
        params![workspace, root_hash(root)?],
    )?;
    Ok(())
}

#[derive(Debug, Serialize)]
pub struct Preview {
    pub binding: bool,
    pub ready: usize,
    pub unchanged: usize,
    pub changes: Vec<Change>,
    pub token: String,
}

#[derive(Debug, Serialize)]
pub struct Change {
    pub path: String,
    pub kind: &'static str,
    pub detail: String,
}

struct Update {
    id: i64,
    revision: i64,
    path: PathBuf,
    hash: Hash,
}

struct Plan {
    preview: Preview,
    workspace: i64,
    root: PathBuf,
    updates: Vec<Update>,
}

#[derive(Default)]
struct Scan {
    // The directory prefix differs between single-notebook and workspace imports.
    base: PathBuf,
    docs: BTreeMap<String, (String, Hash)>,
    resources: BTreeMap<String, Hash>,
    books: BTreeSet<String>,
}

fn relative(base: &Path, path: &Path) -> Result<String> {
    let rel = path
        .strip_prefix(base)
        .map_err(|_| Error::Invalid("源路径超出目录"))?;
    let mut parts = Vec::new();
    for part in rel.iter() {
        let s = part.to_str().ok_or(Error::Invalid("无法识别文件名"))?;
        if s.contains(['\\', ':']) || matches!(s, "." | "..") {
            return Err(Error::Invalid("源路径无效"));
        }
        parts.push(s);
    }
    Ok(parts.join("/"))
}

impl Scan {
    fn resource(&mut self, file: &Path) -> Result<()> {
        let meta = fs::symlink_metadata(file)?;
        if !meta.is_file() || meta.len() > 256 * 1024 * 1024 {
            return Err(Error::Invalid("源资源不是普通文件或超过 256 MiB"));
        }
        let mut reader = fs::File::open(file)?.take(meta.len() + 1);
        let mut hash = Sha256::new();
        let mut buf = [0u8; 32768];
        loop {
            let n = reader.read(&mut buf)?;
            if n == 0 {
                break;
            }
            hash.update(&buf[..n]);
        }
        if reader.limit() != 1 {
            return Err(STALE);
        }
        self.resources
            .insert(relative(&self.base, file)?, hash.finalize().into());
        Ok(())
    }
    fn assets(&mut self, dir: &Path, depth: usize) -> Result<()> {
        if depth > 128 {
            return Err(Error::Invalid("源资源目录过深"));
        }
        if !directory(dir)? {
            return Ok(());
        }
        for path in children(dir)? {
            if path.is_dir() {
                self.assets(&path, depth + 1)?
            } else {
                self.resource(&path)?
            }
        }
        Ok(())
    }
    fn extras(&mut self, dir: &Path, global: bool) -> Result<()> {
        self.assets(&dir.join("assets"), 0)?;
        let storage = dir.join("storage");
        if directory(&storage)? {
            self.assets(&storage.join("av"), 0)?;
            if global {
                self.assets(&storage.join("riff"), 0)?;
            }
        }
        if global {
            self.assets(&dir.join("templates"), 0)?;
        }
        Ok(())
    }
    fn documents(&mut self, dir: &Path, depth: usize) -> Result<()> {
        if depth > 128 {
            return Err(Error::Invalid("源文档目录过深"));
        }
        self.extras(dir, false)?;
        for file in children(dir)? {
            if file.is_dir() {
                if !matches!(
                    file.file_name().and_then(|s| s.to_str()),
                    Some(".siyuan" | "assets" | "storage")
                ) {
                    self.documents(&file, depth + 1)?;
                }
            } else if file.extension().is_some_and(|v| v == "sy") {
                let path = relative(&self.base, &file)?;
                let id = file
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .ok_or(Error::Invalid("文档 ID 无效"))?;
                let hash = Sha256::digest(read(&file, LIMIT)?).into();
                if self.docs.insert(id.to_owned(), (path, hash)).is_some() {
                    return Err(Error::Invalid("源目录中存在同名文档 ID，无法判断移动关系"));
                }
            }
        }
        Ok(())
    }
    fn notebook(&mut self, dir: &Path) -> Result<()> {
        let meta = dir.join(".siyuan");
        let conf = config(&meta.join("conf.json"))?;
        if !conf.is_object()
            || !matches!(conf["encrypted"], Value::Null | Value::Bool(false))
            || !conf["boxCrypt"].is_null()
        {
            return Err(Error::Invalid("不支持从加密或配置异常的笔记本更新"));
        }
        self.books.insert(relative(&self.base, dir)?);
        for file in children(&meta)? {
            if file.is_file()
                && matches!(
                    file.file_name().and_then(|n| n.to_str()),
                    Some("conf.json" | "sort.json" | "assets.json" | "boxDoc.json")
                )
            {
                self.resource(&file)?;
            }
        }
        self.documents(dir, 0)
    }
    fn source(root: &Path) -> Result<Self> {
        let single =
            directory(&root.join(".siyuan"))? && root.join(".siyuan/conf.json").try_exists()?;
        let base = if single {
            root.parent().ok_or(Error::Invalid("笔记本目录无效"))?
        } else {
            root
        };
        let mut scan = Self {
            base: base.to_owned(),
            ..Self::default()
        };
        if single {
            scan.notebook(root)?
        } else {
            for dir in children(root)? {
                if dir.is_dir()
                    && directory(&dir.join(".siyuan"))?
                    && dir.join(".siyuan/conf.json").try_exists()?
                {
                    scan.notebook(&dir)?;
                }
            }
            scan.extras(root, true)?;
        }
        Ok(scan)
    }
}

fn source_dir(path: &Path) -> Result<PathBuf> {
    if !path.is_absolute() || !directory(path)? {
        return Err(Error::Invalid("请填写原导入目录的绝对路径"));
    }
    let data = path.join("data");
    Ok(if directory(&data)? {
        data
    } else {
        path.to_owned()
    })
}

fn checked_document(update: &Update) -> Result<(String, crate::Draft)> {
    if update.path.canonicalize()? != update.path {
        return Err(STALE);
    }
    let bytes = read(&update.path, LIMIT)?;
    if Hash::from(Sha256::digest(&bytes)) != update.hash {
        return Err(STALE);
    }
    let raw = String::from_utf8(bytes).map_err(|_| Error::Invalid("文档不是 UTF-8"))?;
    let (id, draft) = siyuan::parse(&raw)?;
    if !update
        .path
        .file_stem()
        .is_some_and(|name| name == id.as_str())
    {
        return Err(Error::Invalid("文档 ID 与文件名不符"));
    }
    check(&draft)?;
    Ok((raw, draft))
}

fn field(hash: &mut Sha256, bytes: &[u8]) {
    hash.update((bytes.len() as u64).to_le_bytes());
    hash.update(bytes);
}

impl Preview {
    fn add(&mut self, kind: &'static str, path: String, detail: &str) {
        self.changes.push(Change {
            path,
            kind,
            detail: detail.into(),
        });
    }
}

fn plan(db: &Connection, book: i64, path: &Path) -> Result<Plan> {
    let workspace: i64 = db
        .query_row(
            "SELECT workspace FROM books WHERE id=? AND workspace IS NOT NULL",
            [book],
            |r| r.get(0),
        )
        .optional()?
        .ok_or(Error::Invalid("请选择从工作空间导入的笔记本"))?;
    let root = source_dir(path)?.canonicalize()?;
    let fingerprint = root_hash(&root)?;
    let saved: Option<Hash> = db
        .query_row(
            "SELECT root_hash FROM sync_roots WHERE workspace=?",
            [workspace],
            |r| r.get(0),
        )
        .optional()?;
    if saved.is_some_and(|s| s != fingerprint) {
        return Err(Error::Invalid("请选择最初导入的源目录"));
    }
    let mut source = Scan::source(&root)?;
    let books = db
        .prepare("SELECT source_path FROM books WHERE workspace=?")?
        .query_map([workspace], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<BTreeSet<_>>>()?;
    if source.books.is_disjoint(&books) {
        return Err(Error::Invalid("源目录没有与导入时匹配的笔记本"));
    }
    let mut hash = Sha256::new();
    hash.update(fingerprint);
    hash.update(book.to_le_bytes());
    hash.update(workspace.to_le_bytes());
    hash.update([saved.is_some() as u8]);
    for (path, digest) in source
        .docs
        .values()
        .map(|(p, h)| (p, h))
        .chain(source.resources.iter())
    {
        field(&mut hash, path.as_bytes());
        hash.update(digest);
    }
    let mut preview = Preview {
        binding: saved.is_none(),
        ready: 0,
        unchanged: 0,
        changes: vec![],
        token: String::new(),
    };
    let mut affected = false;
    let mut identical = true;
    {
        let mut stmt=db.prepare("SELECT path,data,revision,edited IS NOT NULL FROM resources WHERE workspace=? ORDER BY path")?;
        let mut rows = stmt.query([workspace])?;
        while let Some(r) = rows.next()? {
            let name: String = r.get(0)?;
            field(&mut hash, name.as_bytes());
            hash.update(r.get::<_, i64>(2)?.to_le_bytes());
            let local = r.get::<_, bool>(3)?;
            let original = Hash::from(Sha256::digest(
                r.get_ref(1)?
                    .as_blob()
                    .map_err(|_| Error::Invalid("资源数据无效"))?,
            ));
            hash.update(original);
            let incoming = source.resources.remove(&name);
            identical &= incoming == Some(original);
            if incoming != Some(original) || local {
                affected |= !name.contains("/.siyuan/");
                let detail = match (local, incoming) {
                    (true, Some(digest)) if digest == original => "本地资源已修改",
                    (true, _) => "本地与源资源冲突",
                    (_, None) => "源目录中缺失",
                    (_, Some(_)) => "源资源有修改",
                };
                preview.add("resource", name, detail);
            }
        }
    }
    identical &= source.resources.is_empty();
    for name in source.resources.into_keys() {
        affected |= !name.contains("/.siyuan/");
        preview.add("resource", name, "新增源资源");
    }

    let mut updates = vec![];
    let mut stmt=db.prepare(
        "SELECT n.id,n.source_id,n.source_path,n.revision,n.trash,n.source,h.digest,coalesce(h.revision,1)
         FROM notes n JOIN books b ON b.id=n.book LEFT JOIN sync_heads h ON h.note=n.id
         WHERE b.workspace=? AND n.source_path IS NOT NULL ORDER BY n.id")?;
    let mut rows = stmt.query([workspace])?;
    while let Some(row) = rows.next()? {
        let id: i64 = row.get(0)?;
        let key: String = row.get(1)?;
        let name: String = row.get(2)?;
        let revision: i64 = row.get(3)?;
        let local = row.get::<_, bool>(4)? || row.get::<_, i64>(7)? != revision;
        let baseline = match row.get::<_, Option<Hash>>(6)? {
            Some(digest) => digest,
            None => Sha256::digest(
                row.get_ref(5)?
                    .as_str()
                    .map_err(|_| Error::Invalid("文档原文无效"))?
                    .as_bytes(),
            )
            .into(),
        };
        hash.update(id.to_le_bytes());
        hash.update(revision.to_le_bytes());
        hash.update(baseline);
        hash.update([local as u8]);
        let Some((incoming, digest)) = source.docs.remove(&key) else {
            identical = false;
            preview.add("missing", name, "源文档缺失，本地保留");
            continue;
        };
        identical &= incoming == name && digest == baseline;
        if incoming != name {
            preview.add("moved", name, &incoming);
        } else if digest == baseline {
            if local {
                preview.add("local", name, "保留本地修改")
            } else {
                preview.unchanged += 1;
            }
        } else if local {
            preview.add("conflict", name, "源文档和本地副本均有更改");
        } else {
            let update = Update {
                id,
                revision,
                path: source.base.join(&name),
                hash: digest,
            };
            let (raw, draft) = checked_document(&update)?;
            // Do not silently resolve media/AV references against a stale resource set.
            if affected && depends_on_resources(&raw)? {
                preview.add("conflict", name, "文档可能依赖已变化的资源");
            } else {
                preview.add("update", name, &draft.title);
                updates.push(update);
            }
        }
    }
    identical &= source.docs.is_empty();
    for (name, _) in source.docs.into_values() {
        preview.add("added", name, "新增源文档，未导入");
    }
    if preview.binding && !identical {
        return Err(Error::Invalid(
            "旧版副本没有记录源目录，请先选择与最初快照一致的目录完成绑定",
        ));
    }
    preview.ready = updates.len();
    preview.token = base64::Engine::encode(
        &base64::engine::general_purpose::URL_SAFE_NO_PAD,
        hash.finalize(),
    );
    Ok(Plan {
        preview,
        updates,
        workspace,
        root,
    })
}

fn depends_on_resources(raw: &str) -> Result<bool> {
    let doc: Value = serde_json::from_str(raw.trim_start_matches('\u{feff}'))
        .map_err(|_| Error::Invalid("资源引用无效"))?;
    let normalized = doc.to_string();
    Ok([
        "assets/",
        "AttributeViewID",
        "custom-riff",
        "NodeAudio",
        "NodeVideo",
        "NodeImage",
        "%2F",
        "%2f",
    ]
    .iter()
    .any(|k| normalized.contains(k)))
}

impl Store {
    pub fn preview_local_sync(&self, book: i64, path: &Path) -> Result<Preview> {
        let tx = self.0.unchecked_transaction()?;
        Ok(plan(&tx, book, path)?.preview)
    }
    pub fn apply_local_sync(&mut self, book: i64, path: &Path, token: &str) -> Result<Vec<i64>> {
        let tx = rusqlite::Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        let plan = plan(&tx, book, path)?;
        if token != plan.preview.token {
            return Err(STALE);
        }
        if plan.preview.binding {
            record_source(&tx, plan.workspace, &plan.root)?;
        }
        let mut ids = Vec::with_capacity(plan.updates.len());
        for update in plan.updates {
            let (raw, draft) = checked_document(&update)?;
            // Route through the ordinary history, block, reference and FTS triggers.
            self.write_revision(update.id, update.revision, draft, Some(raw))?;
            tx.execute(
                "INSERT INTO sync_heads(note,revision,digest) VALUES(?,?,?)
                 ON CONFLICT(note) DO UPDATE SET revision=excluded.revision,digest=excluded.digest",
                params![update.id, update.revision + 1, update.hash],
            )?;
            ids.push(update.id);
        }
        tx.commit()?;
        Ok(ids)
    }
}
