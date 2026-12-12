//! Pull selected documents from an explicitly chosen, previously imported workspace.
//! Source documents and resources are immutable. Only accepted revisions get a new head.
use crate::{
    Error, Result, Store, check, siyuan,
    workspace::{children, config, directory, read},
};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
mod documents;
pub(crate) mod links;
use documents::{Parent, Target};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    fs,
    io::Read,
    path::{Path, PathBuf},
};

type Hash = [u8; 32];
const LIMIT: u64 = 32 * 1024 * 1024;
const STALE: Error = Error::Invalid("预览后源目录或本地数据已变化，请重新预览");
const INVALID_CHOICE: Error = Error::Invalid("选择无效、重复或不再可用，请重新预览");

pub(crate) fn init(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS sync_roots (
            workspace INTEGER PRIMARY KEY REFERENCES workspaces(id), root_hash BLOB NOT NULL
         );
         CREATE TABLE IF NOT EXISTS sync_heads (
            note INTEGER PRIMARY KEY REFERENCES notes(id), revision INTEGER NOT NULL, digest BLOB NOT NULL
         );
         CREATE TABLE IF NOT EXISTS sync_paths(
            note INTEGER PRIMARY KEY REFERENCES notes(id), path TEXT NOT NULL
         );
         CREATE TABLE IF NOT EXISTS sync_additions(
            note INTEGER PRIMARY KEY REFERENCES notes(id)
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
    pub selectable: bool,
    pub parent: Option<String>,
}

#[derive(Debug, Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Update,
    Add,
    KeepLocal,
    UseSource,
    Move,
    Recycle,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Choice {
    pub path: String,
    pub action: Action,
}

#[derive(Debug, Serialize)]
pub struct Comparison {
    pub local: crate::Draft,
    pub incoming: crate::Draft,
    pub truncated: bool,
}

struct Update {
    path: PathBuf,
    hash: Hash,
}

struct Plan {
    preview: Preview,
    workspace: i64,
    root: PathBuf,
    jobs: Vec<documents::Job>,
    offered: HashSet<Hash>,
    source_stamp: Hash,
}

#[derive(Default)]
struct Scan {
    // The directory prefix differs between single-notebook and workspace imports.
    base: PathBuf,
    docs: BTreeMap<String, (String, Hash)>,
    resources: BTreeMap<String, Hash>,
    books: BTreeSet<String>,
    positions: BTreeMap<String, i64>,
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
    fn stamp(&self) -> Hash {
        let mut stamp = Sha256::new();
        stamp.update((self.docs.len() as u64).to_le_bytes());
        for (path, digest) in self
            .docs
            .values()
            .map(|(p, h)| (p, h))
            .chain(self.resources.iter())
        {
            field(&mut stamp, path.as_bytes());
            stamp.update(digest);
        }
        stamp.finalize().into()
    }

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
        let sort = meta.join("sort.json");
        if let Some(hash) = self.resources.get(&relative(&self.base, &sort)?) {
            let bytes = read(&sort, 16 * 1024 * 1024)?;
            if Hash::from(Sha256::digest(&bytes)) != *hash {
                return Err(STALE);
            }
            let order: Value =
                serde_json::from_slice(&bytes).map_err(|_| Error::Invalid("排序文件无效"))?;
            if let Some(map) = order.as_object() {
                let book = relative(&self.base, dir)?;
                for (id, pos) in map {
                    if let Some(pos) = pos.as_i64() {
                        self.positions.insert(format!("{book}/{id}"), pos);
                    }
                }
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
            if let Some(path) = crate::workspace::asset_rules_file(root)? {
                scan.resource(&path)?;
            }
            if let Some(path) = crate::workspace::pinned_file(root)? {
                scan.resource(&path)?;
            }
            if let Some(path) = crate::workspace::tag_sort_file(root)? {
                scan.resource(&path)?;
            }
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

impl Update {
    fn read(&self) -> Result<Vec<u8>> {
        if self.path.canonicalize()? != self.path {
            return Err(STALE);
        }
        let bytes = read(&self.path, LIMIT)?;
        if Hash::from(Sha256::digest(&bytes)) != self.hash {
            return Err(STALE);
        }
        Ok(bytes)
    }

    fn parse(&self, bytes: Vec<u8>) -> Result<(String, crate::Draft)> {
        let raw = String::from_utf8(bytes).map_err(|_| Error::Invalid("文档不是 UTF-8"))?;
        let (id, draft) = siyuan::parse(&raw)?;
        if !self
            .path
            .file_stem()
            .is_some_and(|name| name == id.as_str())
        {
            return Err(Error::Invalid("文档 ID 与文件名不符"));
        }
        check(&draft)?;
        Ok((raw, draft))
    }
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
            selectable: false,
            parent: None,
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
    let mut hash = Sha256::new();
    hash.update(b"obobsang/local-sync/selection/v3");
    hash.update(fingerprint);
    hash.update(book.to_le_bytes());
    hash.update(workspace.to_le_bytes());
    hash.update([saved.is_some() as u8]);
    // Include hidden notebooks too. Closing and reopening a notebook
    // must invalidate an outstanding consent, even if the tree matches.
    {
        let mut stmt = db.prepare("SELECT b.id,coalesce(f.version,0),coalesce(f.closed,0),coalesce(f.trashed,0)
            FROM main.books b LEFT JOIN book_flags f ON b.id=f.book WHERE b.workspace=? ORDER BY b.id")?;
        let mut rows = stmt.query([workspace])?;
        while let Some(row) = rows.next()? {
            for i in 0..4 {
                hash.update(row.get::<_, i64>(i)?.to_le_bytes());
            }
        }
    }
    // Only a configuration present in the immutable snapshot establishes
    // provenance. A local book can later collide with a new source folder.
    let mut books = BTreeMap::new();
    {
        let mut stmt = db.prepare(
            "SELECT b.source_path,b.id,b.name,length(r.data)>0 FROM books b
             JOIN resources r ON r.workspace=b.workspace AND r.path=b.source_path||'/.siyuan/conf.json'
             WHERE b.workspace=? ORDER BY b.id",
        )?;
        let mut rows = stmt.query([workspace])?;
        while let Some(row) = rows.next()? {
            let path: String = row.get(0)?;
            let id: i64 = row.get(1)?;
            let imported: bool = row.get(3)?;
            field(&mut hash, path.as_bytes());
            hash.update(id.to_le_bytes());
            field(&mut hash, row.get::<_, String>(2)?.as_bytes());
            hash.update([imported as u8]);
            if imported && books.insert(path, id).is_some() {
                return Err(Error::Invalid("导入的笔记本路径重复"));
            }
        }
    }
    if !books.keys().any(|path| source.books.contains(path)) {
        return Err(Error::Invalid("源目录没有与导入时匹配的笔记本"));
    }
    let source_stamp = source.stamp();
    hash.update(source_stamp);
    let mut preview = Preview {
        binding: saved.is_none(),
        ready: 0,
        unchanged: 0,
        changes: vec![],
        token: String::new(),
    };
    // A locally saved order is an overlay. Never pull a source order over
    // it, or treat this metadata as a missing attachment of a document.
    let (order_revision, mut local_order): (i64, bool) = db
        .query_row(
            "SELECT revision, content IS NOT NULL FROM tag_order_state WHERE scope=?",
            [workspace],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .unwrap_or_default();
    hash.update(order_revision.to_le_bytes());
    let mut affected = false;
    let mut identical = true;
    {
        let mut stmt=db.prepare("SELECT path,data,revision,edited IS NOT NULL FROM resources WHERE workspace=? AND id NOT IN (SELECT target FROM asset_promotions WHERE generated=1) ORDER BY path")?;
        let mut rows = stmt.query([workspace])?;
        while let Some(r) = rows.next()? {
            let name: String = r.get(0)?;
            field(&mut hash, name.as_bytes());
            hash.update(r.get::<_, i64>(2)?.to_le_bytes());
            let local = if name == crate::tags::order::PATH {
                std::mem::take(&mut local_order)
            } else {
                r.get::<_, bool>(3)?
            };
            let bytes = r
                .get_ref(1)?
                .as_blob()
                .map_err(|_| Error::Invalid("资源数据无效"))?;
            // Local-only notebook metadata and AV indexes still affect the token above.
            // Leave any incoming file of the same name in the additions list.
            if local
                && bytes.is_empty()
                && (name == "storage/av/relations.msgpack"
                    || name.ends_with(".json")
                        && (name.starts_with("storage/av/") || name.contains("/storage/av/"))
                    || name.split_once('/').is_some_and(|(_, rest)| {
                        matches!(rest, ".siyuan/conf.json" | ".siyuan/boxDoc.json")
                    }))
            {
                continue;
            }
            let original = Hash::from(Sha256::digest(bytes));
            hash.update(original);
            let incoming = source.resources.remove(&name);
            identical &= incoming == Some(original);
            if incoming != Some(original) || local {
                affected |= !name.contains("/.siyuan/") && name != crate::tags::order::PATH;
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
    for name in std::mem::take(&mut source.resources).into_keys() {
        affected |= !name.contains("/.siyuan/") && name != crate::tags::order::PATH;
        let detail = if name == crate::tags::order::PATH && std::mem::take(&mut local_order) {
            "本地与源标签排序冲突"
        } else {
            "新增源资源"
        };
        preview.add("resource", name, detail);
    }
    if local_order {
        preview.add(
            "resource",
            crate::tags::order::PATH.to_owned(),
            "本地新增标签排序",
        );
    }

    let (jobs, matching, offered) = documents::collect(
        db,
        workspace,
        &books,
        source,
        affected,
        &mut hash,
        &mut preview,
    )?;
    identical &= matching;
    if preview.binding && !identical {
        return Err(Error::Invalid(
            "旧版副本没有记录源目录，请先选择与最初快照一致的目录完成绑定",
        ));
    }
    // Include local eligibility in the token. A newly conflicting ID or an
    // unavailable parent invalidates the entire preview, even for old clients.
    for change in &preview.changes {
        field(&mut hash, change.path.as_bytes());
        field(&mut hash, change.kind.as_bytes());
        field(
            &mut hash,
            change.parent.as_deref().unwrap_or_default().as_bytes(),
        );
        hash.update([change.selectable as u8]);
    }
    preview.token = base64::Engine::encode(
        &base64::engine::general_purpose::URL_SAFE_NO_PAD,
        hash.finalize(),
    );
    Ok(Plan {
        preview,
        jobs,
        offered,
        source_stamp,
        workspace,
        root,
    })
}

fn depends_on_resources(raw: &str) -> Result<bool> {
    let doc: Value = serde_json::from_str(raw.trim_start_matches('\u{feff}'))
        .map_err(|_| Error::Invalid("资源引用无效"))?;
    // Test URL-encoded asset paths without treating ordinary percentages
    // (for example, a progress report) as references to external files.
    static ASSET: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(
            r"(?i)(a|%[46]1)(s|%[57]3){2}(e|%[46]5)(t|%[57]4)(s|%[57]3)([/\\]|%2f|%5c)",
        )
        .expect("asset path pattern")
    });
    let normalized = doc.to_string();
    Ok(ASSET.is_match(&normalized)
        || [
            "AttributeViewID",
            "custom-riff",
            "NodeAudio",
            "NodeVideo",
            "NodeImage",
        ]
        .iter()
        .any(|k| normalized.contains(k)))
}

impl Store {
    pub fn preview_local_sync(&self, book: i64, path: &Path) -> Result<Preview> {
        let tx = self.0.unchecked_transaction()?;
        Ok(plan(&tx, book, path)?.preview)
    }

    pub fn local_sync_compare(
        &self,
        book: i64,
        path: &Path,
        token: &str,
        document: &str,
    ) -> Result<Comparison> {
        let tx = self.0.unchecked_transaction()?;
        let plan = plan(&tx, book, path)?;
        if plan.preview.token != token {
            return Err(STALE);
        }
        let job = plan
            .jobs
            .iter()
            .find(|job| job.name == document)
            .ok_or(INVALID_CHOICE)?;
        let id = match job.target {
            Target::Replace {
                id, local: true, ..
            }
            | Target::Move { id, .. } => id,
            _ => return Err(INVALID_CHOICE),
        };
        let note = self.get(id)?;
        let update = job.update.as_ref().ok_or(INVALID_CHOICE)?;
        let (_, mut incoming) = update.parse(update.read()?)?;
        let mut local = crate::Draft {
            title: note.title,
            body: note.body,
        };
        let mut truncated = false;
        for body in [&mut local.body, &mut incoming.body] {
            if body.len() > 65536 {
                body.truncate(body.floor_char_boundary(65536));
                truncated = true;
            }
        }
        Ok(Comparison {
            local,
            incoming,
            truncated,
        })
    }

    // Existing callers only apply safe updates. New files and conflicts always
    // require a path and a deliberate choice from a matching preview.
    pub fn apply_local_sync(&mut self, book: i64, path: &Path, token: &str) -> Result<Vec<i64>> {
        self.apply_selection(book, path, token, None)
    }

    pub fn apply_sync_selection(
        &mut self,
        book: i64,
        path: &Path,
        token: &str,
        choices: Vec<Choice>,
    ) -> Result<Vec<i64>> {
        self.apply_selection(book, path, token, Some(choices))
    }

    fn apply_selection(
        &mut self,
        book: i64,
        path: &Path,
        token: &str,
        choices: Option<Vec<Choice>>,
    ) -> Result<Vec<i64>> {
        let tx = rusqlite::Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        let plan = plan(&tx, book, path)?;
        if token != plan.preview.token {
            return Err(STALE);
        }
        let mut selected = BTreeMap::new();
        if let Some(choices) = choices {
            if choices.is_empty() && !plan.preview.binding {
                return Err(INVALID_CHOICE);
            }
            for choice in choices {
                if selected.insert(choice.path, choice.action).is_some() {
                    return Err(INVALID_CHOICE);
                }
            }
        } else {
            for job in &plan.jobs {
                if job.accepts(Action::Update) {
                    selected.insert(job.name.clone(), Action::Update);
                }
            }
        }
        if plan.preview.binding {
            record_source(&tx, plan.workspace, &plan.root)?;
        }
        let structural = selected
            .values()
            .any(|a| matches!(a, Action::Move | Action::Recycle));
        let mut ids = Vec::with_capacity(selected.len());
        let mut inserted = BTreeMap::new();
        let mut removed = HashSet::new();
        let mut changed = Vec::new();
        let mut recycled = Vec::new();
        for job in plan.jobs {
            let Some(action) = selected.remove(&job.name) else {
                continue;
            };
            if !job.accepts(action) {
                return Err(INVALID_CHOICE);
            }
            if let Target::Recycle { id, revision } = job.target {
                if crate::notebook::document_book(&tx, id)?.is_some()
                    || tx.execute(
                        "UPDATE main.notes SET trash=1,revision=revision+1,updated=unixepoch()
                        WHERE id=?1 AND revision=?2 AND trash=0
                        AND NOT EXISTS(SELECT 1 FROM main.notes WHERE parent=?1)",
                        (id, revision),
                    )? != 1
                {
                    return Err(STALE);
                }
                // Keep the baseline unchanged. Restoring this note manually
                // is a local decision and must not trigger another removal.
                removed.extend(crate::blocks::removed_ids(&tx, id, "{}")?);
                recycled.push(id);
                ids.push(id);
                continue;
            }
            let update = job.update.ok_or(INVALID_CHOICE)?;
            let (raw, draft) = update.parse(update.read()?)?;
            let (id, head) = match job.target {
                Target::Add {
                    key,
                    book,
                    parent,
                    position,
                } => {
                    let parent: Option<i64> = match parent {
                        None => None,
                        Some(Parent::Existing(id)) => Some(id),
                        Some(Parent::Pending(path)) => Some(
                            *inserted
                                .get(&path)
                                .ok_or(Error::Invalid("请同时选择新增父文档"))?,
                        ),
                    };
                    tx.execute("INSERT INTO main.notes(book,title,body,source_id,source,parent,position,source_path)
                        VALUES(?,?,?,?,?,?,?,?)",
                        params![book,draft.title,draft.body,key,raw,parent,position,job.name])?;
                    let id = tx.last_insert_rowid();
                    tx.execute("INSERT INTO sync_additions(note) VALUES(?)", [id])?;
                    inserted.insert(job.name, id);
                    (id, 1)
                }
                Target::Recycle { .. } => unreachable!(),
                Target::Move {
                    id,
                    revision,
                    book,
                    parent,
                    branch,
                    changed: content,
                } => {
                    // A text edit and a move are distinct revisions, as
                    // when done manually. Both succeed or both roll back.
                    let current = if content {
                        removed.extend(crate::blocks::removed_ids(&tx, id, &raw)?);
                        self.write_revision(id, revision, draft, Some(raw))?
                    } else {
                        revision
                    };
                    Store::move_note_in(&tx, id, current, parent, book)?;
                    let mut save = tx.prepare_cached(
                        "INSERT INTO sync_paths(note,path) VALUES(?,?)
                        ON CONFLICT(note) DO UPDATE SET path=excluded.path",
                    )?;
                    for (note, path) in branch {
                        save.execute((note, path))?;
                    }
                    (id, current + 1)
                }
                // Revision zero cannot match any saved note. This acknowledges
                // this exact digest without making the next conflict automatic.
                Target::Replace { id, .. } if action == Action::KeepLocal => (id, 0),
                Target::Replace { id, revision, .. } => {
                    removed.extend(crate::blocks::removed_ids(&tx, id, &raw)?);
                    (id, self.write_revision(id, revision, draft, Some(raw))?)
                }
            };
            tx.execute(
                "INSERT INTO sync_heads(note,revision,digest) VALUES(?,?,?)
                ON CONFLICT(note) DO UPDATE SET revision=excluded.revision,digest=excluded.digest",
                params![id, head, update.hash],
            )?;
            if action != Action::KeepLocal {
                changed.push(id);
            }
            ids.push(id);
        }
        if !selected.is_empty() {
            return Err(INVALID_CHOICE);
        }
        links::check(&tx, plan.workspace, &removed)?;
        links::check_incoming(&tx, plan.workspace, &changed, &plan.offered)?;
        if !recycled.is_empty()
            && !changed.is_empty()
            && !links::indirect(&tx, plan.workspace, recycled.into_iter())?.is_empty()
        {
            return Err(Error::Invalid("新内容引用了待回收文档，已取消本次同步"));
        }
        // Neither the absence of a file nor an entire moved subtree can
        // be validated by reading the root .sy alone. Recheck before commit
        // so files that reappear during a long batch roll back all changes.
        if structural
            && (source_dir(path)?.canonicalize()? != plan.root
                || Scan::source(&plan.root)?.stamp() != plan.source_stamp)
        {
            return Err(STALE);
        }
        tx.commit()?;
        Ok(ids)
    }
}
