use crate::{Error, Result, Store, check, siyuan};
use rusqlite::{Connection, params};
use serde::Serialize;
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs,
    io::Read,
    path::{Path, PathBuf},
};

#[derive(Debug, Serialize)]
pub struct Report {
    pub workspace: i64,
    pub books: Vec<i64>,
    pub notes: usize,
    pub files: usize,
    pub bytes: u64,
}
#[derive(Debug, Serialize)]
pub struct Entry {
    pub id: i64,
    pub title: String,
    pub parent: Option<i64>,
    pub position: i64,
    pub notebook_document: bool,
}
#[derive(Debug, Serialize)]
pub struct Resource {
    pub id: i64,
    pub path: String,
    pub bytes: i64,
}

fn name(path: &Path) -> Result<&str> {
    let n = path
        .file_name()
        .and_then(|v| v.to_str())
        .ok_or(Error::Invalid("文件名无法识别"))?;
    if n.contains(['\\', ':', '\0']) || n == ".." || n == "." {
        return Err(Error::Invalid("文件名不安全"));
    }
    Ok(n)
}

pub(crate) fn children(path: &Path) -> Result<Vec<PathBuf>> {
    let mut entries = Vec::new();
    for item in fs::read_dir(path)? {
        let item = item?;
        let ty = item.file_type()?;
        if !ty.is_dir() && !ty.is_file() {
            return Err(Error::File(format!(
                "不支持链接或特殊文件 {}",
                item.path().display()
            )));
        }
        entries.push(item.path());
    }
    entries.sort();
    Ok(entries)
}

pub(crate) fn read(path: &Path, limit: u64) -> Result<Vec<u8>> {
    read_with_metadata(path, limit).map(|v| v.0)
}

fn read_with_metadata(path: &Path, limit: u64) -> Result<(Vec<u8>, fs::Metadata)> {
    let info = fs::symlink_metadata(path)?;
    if !info.is_file() || info.len() > limit {
        return Err(Error::File(format!(
            "文件超限或不是普通文件 {}",
            path.display()
        )));
    }
    let mut buf = Vec::with_capacity(info.len() as usize);
    fs::File::open(path)?
        .take(limit + 1)
        .read_to_end(&mut buf)?;
    if buf.len() as u64 != info.len() {
        return Err(Error::Invalid("导入期间文件发生变化"));
    }
    Ok((buf, info))
}

pub(crate) fn config(path: &Path) -> Result<Value> {
    let bytes = read(path, 16 * 1024 * 1024)?;
    serde_json::from_slice(&bytes).map_err(|_| Error::File(format!("无效配置 {}", path.display())))
}

pub(crate) fn directory(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_symlink() => Err(Error::Invalid("工作空间内不支持符号链接")),
        Ok(m) => Ok(m.is_dir()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}

// Only import the known global metadata file. In particular, importing an
// individual notebook never grants access to its parent directory's settings.
pub(crate) fn tag_sort_file(data: &Path) -> Result<Option<PathBuf>> {
    if !directory(&data.join(".siyuan"))? {
        return Ok(None);
    }
    metadata_file(
        data.join(crate::tags::order::PATH),
        "标签排序不是普通文件或超过 16 MiB",
    )
}

pub(crate) const ASSET_RULES: &str = ".siyuan/assets-cleanup-ignore";

pub(crate) fn asset_rules_file(data: &Path) -> Result<Option<PathBuf>> {
    if !directory(&data.join(".siyuan"))? {
        return Ok(None);
    }
    let file = data.join(ASSET_RULES);
    match fs::symlink_metadata(&file) {
        Ok(m) if m.is_file() && m.len() <= 1 << 20 => Ok(Some(file)),
        Ok(_) => Err(Error::Invalid("附件忽略规则不是普通文件或超过 1 MiB")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

pub(crate) const PINS: &str = "storage/pinned-docs.json";

pub(crate) fn pinned_file(data: &Path) -> Result<Option<PathBuf>> {
    if !directory(&data.join("storage"))? {
        return Ok(None);
    }
    metadata_file(data.join(PINS), "置顶文档配置不是普通文件或超过 16 MiB")
}

fn metadata_file(path: PathBuf, error: &'static str) -> Result<Option<PathBuf>> {
    match fs::symlink_metadata(&path) {
        Ok(m) if m.is_file() && m.len() <= 16 * 1024 * 1024 => Ok(Some(path)),
        Ok(_) => Err(Error::Invalid(error)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

struct Loader<'a> {
    db: &'a Connection,
    root: PathBuf,
    report: Report,
}

impl<'db> Loader<'db> {
    fn new(db: &'db Connection, root: PathBuf) -> Result<Self> {
        // Kept separate from snapshot data. Never backfill these from the
        // filesystem on a read request or during an existing profile upgrade.
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS asset_times(
            asset INTEGER PRIMARY KEY REFERENCES resources(id) ON DELETE CASCADE,
            created_ms INTEGER NOT NULL,modified_ms INTEGER NOT NULL)",
        )?;
        db.execute("INSERT INTO workspaces DEFAULT VALUES", [])?;
        Ok(Self {
            db,
            root,
            report: Report {
                workspace: db.last_insert_rowid(),
                books: vec![],
                notes: 0,
                files: 0,
                bytes: 0,
            },
        })
    }

    fn relative(&self, path: &Path) -> Result<String> {
        let mut parts = vec![];
        for c in path
            .strip_prefix(&self.root)
            .map_err(|_| Error::Invalid("超出工作空间"))?
            .iter()
        {
            parts.push(name(Path::new(c))?);
        }
        Ok(parts.join("/"))
    }
    fn resource(&mut self, path: &Path) -> Result<()> {
        let (data, info) = read_with_metadata(path, 256 * 1024 * 1024)?;
        let relative = self.relative(path)?;
        self.db.execute(
            "INSERT INTO resources(workspace,path,data) VALUES(?,?,?)",
            params![self.report.workspace, relative, data],
        )?;
        if relative.starts_with("assets/")
            && let Ok(modified) = info.modified()
        {
            let ms = |t: std::time::SystemTime| {
                chrono::DateTime::<chrono::Utc>::from(t).timestamp_millis()
            };
            self.db
                .prepare_cached(
                    "INSERT INTO asset_times(asset,created_ms,modified_ms) VALUES(?,?,?)",
                )?
                .execute((
                    self.db.last_insert_rowid(),
                    ms(info.created().unwrap_or(modified)),
                    ms(modified),
                ))?;
        }
        self.report.bytes += data.len() as u64;
        self.report.files += 1;
        Ok(())
    }
    fn resources(&mut self, path: &Path, depth: usize) -> Result<()> {
        if depth > 128 {
            return Err(Error::Invalid("附件目录过深"));
        }
        for entry in children(path)? {
            if entry.is_dir() {
                self.resources(&entry, depth + 1)?
            } else {
                self.resource(&entry)?
            }
        }
        Ok(())
    }
    fn extras(&mut self, dir: &Path) -> Result<()> {
        let assets = dir.join("assets");
        if directory(&assets)? {
            self.resources(&assets, 0)?
        }
        let storage = dir.join("storage");
        if directory(&storage)? && directory(&storage.join("av"))? {
            self.resources(&storage.join("av"), 0)?
        }
        Ok(())
    }
    fn notebook(&mut self, dir: &Path) -> Result<()> {
        let meta = dir.join(".siyuan");
        if !directory(&meta)? {
            return Err(Error::Invalid("笔记本配置缺失"));
        }
        let conf = config(&meta.join("conf.json"))?;
        if !matches!(&conf["encrypted"], Value::Null | Value::Bool(false))
            || !conf["boxCrypt"].is_null()
        {
            return Err(Error::Invalid("检测到加密笔记本，整批导入已取消"));
        }
        let label = conf["name"]
            .as_str()
            .filter(|v| !v.trim().is_empty())
            .unwrap_or(name(dir)?);
        let mut title = label.to_owned();
        let mut n = 1;
        while self.db.execute(
            "INSERT OR IGNORE INTO main.books(name,workspace,source_path) VALUES(?,?,?)",
            params![title, self.report.workspace, self.relative(dir)?],
        )? == 0
        {
            n += 1;
            title = format!("{label} ({n})");
        }
        let book = self.db.last_insert_rowid();
        self.report.books.push(book);
        for file in children(&meta)? {
            if file.is_file()
                && matches!(
                    name(&file)?,
                    "conf.json" | "sort.json" | "assets.json" | "boxDoc.json"
                )
            {
                self.resource(&file)?;
            }
        }
        let sort = meta.join("sort.json");
        let order = if sort.try_exists()? {
            config(&sort)?
        } else {
            Value::Null
        };
        self.documents(dir, book, None, &order, 0)
    }
    fn documents(
        &mut self,
        dir: &Path,
        book: i64,
        parent: Option<i64>,
        order: &Value,
        depth: usize,
    ) -> Result<()> {
        if depth > 128 {
            return Err(Error::Invalid("文档目录过深"));
        }
        let entries = children(dir)?;
        let mut ids = BTreeMap::new();
        for file in entries
            .iter()
            .filter(|p| p.is_file() && p.extension().is_some_and(|v| v == "sy"))
        {
            let raw = String::from_utf8(read(file, siyuan::MAX_DOCUMENT_BYTES as u64)?)
                .map_err(|_| Error::Invalid("文档不是 UTF-8"))?;
            let (id, d) = siyuan::parse(&raw)
                .map_err(|e| Error::File(format!("{} · {e}", file.display())))?;
            if file.file_stem() != Some(id.as_ref()) {
                return Err(Error::File(format!(
                    "文档 ID 与路径不匹配 {}",
                    file.display()
                )));
            }
            check(&d)?;
            if siyuan::existing_document(self.db, &id)?.is_some() {
                return Err(Error::File(format!("文档 {id} 已经存在，未导入任何内容")));
            }
            let pos = order[&id].as_i64().unwrap_or(i64::MAX);
            self.db.execute(
                "INSERT INTO main.notes(book,title,body,source_id,source,parent,position,source_path)
                 VALUES(?,?,?,?,?,?,?,?)",
                params![
                    book,
                    d.title,
                    d.body,
                    id,
                    raw,
                    parent,
                    pos,
                    self.relative(file)?
                ],
            )?;
            ids.insert(id, self.db.last_insert_rowid());
            self.report.notes += 1;
        }
        self.extras(dir)?;
        for sub in entries.iter().filter(|p| p.is_dir()) {
            let folder = name(sub)?;
            if matches!(folder, ".siyuan" | "assets" | "storage") {
                continue;
            }
            if let Some(id) = ids.get(folder) {
                self.documents(sub, book, Some(*id), order, depth + 1)?;
            } else if folder.len() == 22
                || children(sub)?
                    .iter()
                    .any(|f| f.extension().is_some_and(|e| e == "sy"))
            {
                return Err(Error::File(format!("找不到父文档 {folder}.sy")));
            }
        }
        Ok(())
    }
}

// SY archives are transport copies, not bound to a directory for incremental sync.
// Caller owns the transaction and registers visibility after validating identities.
pub(crate) fn load_package(db: &Connection, root: &Path, folder: &str) -> Result<Report> {
    let mut loader = Loader::new(db, root.to_owned())?;
    loader.notebook(&root.join(folder))?;
    loader.extras(root)?;
    for extra in ["storage/riff", "emojis"] {
        let dir = root.join(extra);
        if directory(&dir)? {
            loader.resources(&dir, 0)?
        }
    }
    let report = loader.report;
    crate::ocr::index_workspace(db, report.workspace)?;
    db.execute(
        "INSERT INTO workspace_origins(workspace,full_import) VALUES(?,1)",
        [report.workspace],
    )?;
    Ok(report)
}

impl Store {
    pub fn import_workspace(&mut self, root: &Path) -> Result<Report> {
        if !root.is_absolute() || !directory(root)? {
            return Err(Error::Invalid("请输入工作空间或笔记本目录的绝对路径"));
        }
        let root = if directory(&root.join("data"))? {
            root.join("data")
        } else {
            root.to_owned()
        };
        let single = directory(&root.join(".siyuan"))? && root.join(".siyuan/conf.json").is_file();
        let tx = self.0.transaction()?;
        let mut loader = Loader::new(
            &tx,
            if single {
                root.parent()
                    .ok_or(Error::Invalid("无法导入根目录"))?
                    .to_owned()
            } else {
                root.clone()
            },
        )?;
        if single {
            loader.notebook(&root)?
        } else {
            for dir in children(&root)?.iter().filter(|p| p.is_dir()) {
                if directory(&dir.join(".siyuan"))? && dir.join(".siyuan/conf.json").try_exists()? {
                    loader.notebook(dir)?
                }
            }
            if loader.report.books.is_empty() {
                return Err(Error::Invalid("没有发现思源笔记本"));
            }
            loader.extras(&root)?;
            if let Some(path) = tag_sort_file(&root)? {
                loader.resource(&path)?;
            }
            if let Some(path) = asset_rules_file(&root)? {
                loader.resource(&path)?;
            }
            if let Some(path) = pinned_file(&root)? {
                loader.resource(&path)?;
            }
            let riff = root.join("storage/riff");
            if directory(&riff)? {
                loader.resources(&riff, 0)?;
            }
            let templates = root.join("templates");
            if directory(&templates)? {
                loader.resources(&templates, 0)?;
            }
        }
        let report = loader.report;
        crate::ocr::index_workspace(&tx, report.workspace)?;
        crate::local_sync::record_source(&tx, report.workspace, &root)?;
        tx.execute(
            "INSERT INTO workspace_origins(workspace, full_import) VALUES(?,?)",
            params![report.workspace, !single],
        )?;
        crate::book_state::register(&tx)?;
        tx.commit()?;
        Ok(report)
    }
    pub fn tree(&self, book: i64) -> Result<Vec<Entry>> {
        let mut q = self.0.prepare(concat!(
            "SELECT n.id,n.title,p.id,n.position,",
            include_str!("notebook_document.sql"),
            " FROM notes n JOIN books b ON b.id=n.book
             LEFT JOIN notes p ON p.id=n.parent AND p.trash=0 WHERE n.book=? AND n.trash=0
             ORDER BY n.position,n.title,n.id"
        ))?;
        Ok(q.query_map([book], |r| {
            Ok(Entry {
                id: r.get(0)?,
                title: r.get(1)?,
                parent: r.get(2)?,
                position: r.get(3)?,
                notebook_document: r.get(4)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?)
    }
    pub fn resources(&self, book: i64) -> Result<Vec<Resource>> {
        // Document assets follow the owning note in the UI, but report their
        // original paths to keep the imported snapshot traceable.
        let mut q = self.0.prepare(
            "WITH files AS (
                 SELECT r.id,r.path,length(coalesce(r.edited,r.data)) AS bytes,b.source_path,
                        instr(r.path,'/assets/') AS marker
                 FROM current_resources r JOIN books b ON r.workspace=b.workspace WHERE b.id=?1
             )
             SELECT f.id,f.path,f.bytes FROM files f
             LEFT JOIN main.notes n ON f.marker>0
                 AND n.source_path=substr(f.path,1,f.marker-1)||'.sy'
             WHERE CASE WHEN n.id IS NOT NULL THEN n.book=?1
                        ELSE instr(f.path,f.source_path||'/')=1
                             OR f.path LIKE 'assets/%' OR f.path LIKE 'storage/av/%' END
             ORDER BY f.path",
        )?;
        Ok(q.query_map([book], |r| {
            Ok(Resource {
                id: r.get(0)?,
                path: r.get(1)?,
                bytes: r.get(2)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?)
    }
    pub fn export_snapshot(&self, book: i64, output: &Path) -> Result<()> {
        let workspace: i64 = self.0.query_row(
            "SELECT workspace FROM main.books WHERE id=? AND workspace IS NOT NULL",
            [book],
            |r| r.get(0),
        )?;
        fs::create_dir(output)?;
        // Read-only v6 profiles from older releases may not yet have this
        // optional table. Files pulled later never belong to the first snapshot.
        let initial = if self.0.table_exists(None, "sync_additions")? {
            "AND NOT EXISTS(SELECT 1 FROM sync_additions WHERE note=notes.id)"
        } else {
            ""
        };
        let mut q = self.0.prepare(&format!(
            "SELECT source_path,CAST(source AS BLOB) FROM main.notes
    WHERE book IN (SELECT id FROM main.books WHERE workspace=?1) AND source_path IS NOT NULL {initial}
    UNION ALL SELECT path,data FROM resources WHERE workspace=?1
    AND id NOT IN (SELECT target FROM asset_promotions WHERE generated=1)
    AND NOT ((path GLOB 'storage/riff/v2/writers/*/segments/*.json' OR path='storage/riff/v2/manifest.json'
              OR path='storage/av/relations.msgpack' OR path GLOB 'storage/av/*.json' OR path GLOB '*/storage/av/*.json' OR path GLOB '*/.siyuan/conf.json' OR path GLOB '*/.siyuan/boxDoc.json') AND length(data)=0 AND edited IS NOT NULL)"
        ))?;
        let mut rows = q.query([workspace])?;
        while let Some(row) = rows.next()? {
            let rel: String = row.get(0)?;
            crate::export::write_file(output, &rel, &row.get::<_, Vec<u8>>(1)?)?;
        }
        Ok(())
    }
}

// Source paths identify the imported snapshot and document-local files. They stay
// fixed even when current hierarchy or notebook changes. Only notebook-scoped
// dependencies can change resolution within one workspace.
fn check_scoped_resources(db: &Connection, root: i64, from: i64, to: i64) -> Result<()> {
    let (same, imported): (bool, bool) = db.query_row(
        "SELECT a.workspace IS b.workspace, a.workspace IS NOT NULL
         FROM books a JOIN books b ON b.id=? WHERE a.id=?",
        params![to, from],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    if !same {
        return Err(Error::Invalid("不能跨工作空间移动文档"));
    }
    if !imported {
        return Ok(());
    }

    // A history restore must not silently resolve an old link to different
    // bytes. Include trashed descendants and old revisions in the same check.
    let mut scoped = db.prepare(
        "WITH RECURSIVE branch(id) AS (
             SELECT ?1 UNION SELECT n.id FROM notes n JOIN branch b ON b.id=n.parent
         ), versions(id,body,structure) AS (
             SELECT id,body,structure FROM notes WHERE id IN branch
             UNION ALL SELECT note,body,structure FROM history WHERE note IN branch
         ), refs(id,key,value) AS MATERIALIZED (
             SELECT id,'body',body FROM versions WHERE instr(body,'assets/')>0
             UNION ALL
             SELECT v.id,j.key,j.atom FROM versions v,json_tree(ltrim(v.structure,char(65279))) j
             WHERE j.type='text' AND (j.key='AttributeViewID' OR instr(j.atom,'assets/')>0
                   OR (j.key IN ('TextMarkAHref','Data') AND instr(j.atom,'%')>0))
         ), changed(path) AS (
             SELECT DISTINCT substr(r.path,length(b.source_path)+2)
             FROM books b JOIN resources r ON r.workspace=b.workspace
             JOIN books other ON other.id IN (?2,?3) AND other.id<>b.id
             LEFT JOIN resources alt ON alt.workspace=r.workspace
                  AND alt.path=other.source_path||substr(r.path,length(b.source_path)+1)
             WHERE b.id IN (?2,?3) AND instr(r.path,b.source_path||'/assets/')=1
                   AND alt.data IS NOT r.data
         )
         SELECT EXISTS (
             SELECT 1 FROM branch JOIN attachments a ON branch.id=a.note
             JOIN books b ON b.id=?3
             JOIN resources r ON r.workspace=b.workspace AND r.path=b.source_path||'/'||a.path
         ) OR EXISTS (
             SELECT 1 FROM refs v JOIN notes n ON n.id=v.id JOIN books b ON b.id=n.book
             JOIN changed c
             WHERE (instr(v.value,c.path)>0 OR instr(v.value,'%')>0)
             AND NOT EXISTS (
                 SELECT 1 FROM resources r WHERE r.workspace=b.workspace
                 AND r.path=substr(n.source_path,1,length(n.source_path)-3)||'/'||c.path
             )
             AND NOT EXISTS (SELECT 1 FROM attachments a WHERE a.note=v.id AND a.path=c.path)
         ) OR EXISTS (
             SELECT 1 FROM refs j
             JOIN books b ON b.id IN (?2,?3) JOIN resources r ON r.workspace=b.workspace
             WHERE j.key='AttributeViewID' AND instr(r.path,b.source_path||'/')=1
             AND r.path LIKE '%/storage/av/'||j.value||'.json'
         )",
    )?;
    if scoped.query_row(params![root, from, to], |r| r.get::<_, bool>(0))? {
        return Err(Error::Invalid(
            "文档或历史版本依赖笔记本专属附件或数据库，移动可能导致引用失效",
        ));
    }
    Ok(())
}

impl Store {
    pub fn move_note(
        &mut self,
        id: i64,
        revision: i64,
        parent: Option<i64>,
        book: i64,
    ) -> Result<()> {
        let tx = self
            .0
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        Self::move_note_in(&tx, id, revision, parent, book)?;
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn move_note_in(
        tx: &rusqlite::Transaction<'_>,
        id: i64,
        revision: i64,
        parent: Option<i64>,
        book: i64,
    ) -> Result<()> {
        let (note_book, current): (i64, i64) = tx.query_row(
            "SELECT book,revision FROM notes WHERE id=? AND trash=0",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        if current != revision {
            return Err(Error::Conflict);
        }
        if crate::notebook::document_book(tx, id)?.is_some() {
            return Err(Error::Invalid("笔记本文档不能移动"));
        }
        // A notebook document acts as the virtual root. Children of that
        // target are stored directly in the notebook, beside its .sy file.
        let parent = match parent {
            Some(p) if crate::notebook::document_book(tx, p)? == Some(book) => None,
            other => other,
        };
        let depth: i64 = if let Some(p) = parent {
            let (cycle, depth): (bool, i64) = tx.query_row(
                "WITH RECURSIVE parents(id,parent) AS (
                    SELECT id,parent FROM notes WHERE id=?1 AND book=?2 AND trash=0
                    UNION SELECT n.id,n.parent FROM notes n JOIN parents a ON a.parent=n.id
                ) SELECT EXISTS(SELECT 1 FROM parents WHERE id=?3), count(*) FROM parents",
                params![p, book, id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            if cycle || depth == 0 {
                return Err(Error::Invalid("父文档不存在或会产生循环"));
            }
            depth
        } else {
            0
        };
        let valid: bool = tx.query_row(
            "WITH RECURSIVE branch(id,book,depth) AS (
                SELECT id,book,?2 FROM notes WHERE id=?1
                UNION ALL SELECT n.id,n.book,b.depth+1 FROM notes n JOIN branch b ON b.id=n.parent
                WHERE b.depth<=128
            ) SELECT NOT EXISTS(SELECT 1 FROM branch WHERE depth>128 OR book<>?3)",
            params![id, depth, note_book],
            |r| r.get(0),
        )?;
        if !valid {
            return Err(Error::Invalid("文档层级超过上限或子树异常"));
        }
        if note_book != book {
            check_scoped_resources(tx, id, note_book, book)?;
            tx.execute(
                "WITH RECURSIVE children(id) AS (
                    SELECT id FROM notes WHERE parent=?1
                    UNION SELECT n.id FROM notes n JOIN children c ON n.parent=c.id
                ) UPDATE main.notes SET book=?2,revision=revision+1,updated=unixepoch()
                  WHERE id IN children",
                params![id, book],
            )?;
        }
        let count = tx.execute(
            "UPDATE main.notes SET book=?,parent=?,position=0,revision=revision+1,updated=unixepoch()
             WHERE id=? AND revision=?",
            params![book, parent, id, revision],
        )?;
        if count != 1 {
            return Err(Error::Conflict);
        }
        Ok(())
    }
}
