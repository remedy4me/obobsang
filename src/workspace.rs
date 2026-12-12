use crate::{Error, Result, Store, check, siyuan};
use rusqlite::{Connection, params};
use serde::Serialize;
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs,
    io::{Read, Write},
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

fn children(path: &Path) -> Result<Vec<PathBuf>> {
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

fn read(path: &Path, limit: u64) -> Result<Vec<u8>> {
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
    Ok(buf)
}

fn config(path: &Path) -> Result<Value> {
    let bytes = read(path, 16 * 1024 * 1024)?;
    serde_json::from_slice(&bytes).map_err(|_| Error::File(format!("无效配置 {}", path.display())))
}

fn directory(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_symlink() => Err(Error::Invalid("工作空间内不支持符号链接")),
        Ok(m) => Ok(m.is_dir()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}

struct Loader<'a> {
    db: &'a Connection,
    root: PathBuf,
    report: Report,
}

impl Loader<'_> {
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
        let data = read(path, 256 * 1024 * 1024)?;
        self.db.execute(
            "INSERT INTO resources(workspace,path,data) VALUES(?,?,?)",
            params![self.report.workspace, self.relative(path)?, data],
        )?;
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
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .unwrap_or(name(dir)?);
        let mut title = label.to_owned();
        let mut n = 1;
        while self.db.execute(
            "INSERT OR IGNORE INTO books(name,workspace,source_path) VALUES(?,?,?)",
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
            let raw = String::from_utf8(read(file, 32 * 1024 * 1024)?)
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
            let pos = order[&id].as_i64().unwrap_or(i64::MAX);
            let count = self.db.execute(
                "INSERT INTO notes(book,title,body,source_id,source,parent,position,source_path)
       VALUES(?,?,?,?,?,?,?,?) ON CONFLICT(source_id) DO NOTHING",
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
            if count == 0 {
                return Err(Error::File(format!("文档 {id} 已经存在，未导入任何内容")));
            }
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
        tx.execute("INSERT INTO workspaces DEFAULT VALUES", [])?;
        let mut loader = Loader {
            db: &tx,
            root: if single {
                root.parent()
                    .ok_or(Error::Invalid("无法导入根目录"))?
                    .to_owned()
            } else {
                root.clone()
            },
            report: Report {
                workspace: tx.last_insert_rowid(),
                books: vec![],
                notes: 0,
                files: 0,
                bytes: 0,
            },
        };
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
        }
        let report = loader.report;
        tx.commit()?;
        Ok(report)
    }
    pub fn tree(&self, book: i64) -> Result<Vec<Entry>> {
        let mut q = self.0.prepare(
            "SELECT n.id,n.title,p.id,n.position FROM notes n
   LEFT JOIN notes p ON p.id=n.parent AND p.trash=0 WHERE n.book=? AND n.trash=0
   ORDER BY n.position,n.title,n.id",
        )?;
        Ok(q.query_map([book], |r| {
            Ok(Entry {
                id: r.get(0)?,
                title: r.get(1)?,
                parent: r.get(2)?,
                position: r.get(3)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?)
    }
    pub fn resources(&self, book: i64) -> Result<Vec<Resource>> {
        let mut q=self.0.prepare("SELECT r.id,r.path,length(r.data) FROM resources r JOIN books b ON r.workspace=b.workspace
   WHERE b.id=? AND (instr(r.path,b.source_path||'/')=1 OR r.path LIKE 'assets/%' OR r.path LIKE 'storage/av/%') ORDER BY r.path")?;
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
            "SELECT workspace FROM books WHERE id=? AND workspace IS NOT NULL",
            [book],
            |r| r.get(0),
        )?;
        fs::create_dir(output)?;
        let mut q = self.0.prepare(
            "SELECT source_path,CAST(source AS BLOB) FROM notes
    WHERE book IN (SELECT id FROM books WHERE workspace=?1) AND source_path IS NOT NULL
    UNION ALL SELECT path,data FROM resources WHERE workspace=?1",
        )?;
        let mut rows = q.query([workspace])?;
        while let Some(row) = rows.next()? {
            let rel: String = row.get(0)?;
            let mut file = output.to_owned();
            for part in rel.split('/') {
                if part.is_empty() || name(Path::new(part))? != part {
                    return Err(Error::Invalid("无效的导出路径"));
                }
                file.push(part);
            }
            fs::create_dir_all(file.parent().ok_or(Error::Invalid("无效的导出目录"))?)?;
            let mut out = fs::File::create_new(file)?;
            out.write_all(&row.get::<_, Vec<u8>>(1)?)?;
        }
        Ok(())
    }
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
        let note_book: i64 =
            tx.query_row("SELECT book FROM notes WHERE id=? AND trash=0", [id], |r| {
                r.get(0)
            })?;
        if let Some(p) = parent {
            let valid: bool = tx.query_row(
                "WITH RECURSIVE parents(id,parent) AS (
      SELECT id,parent FROM notes WHERE id=?1 AND book=?2 AND trash=0
      UNION SELECT n.id,n.parent FROM notes n JOIN parents a ON a.parent=n.id
    ) SELECT EXISTS(SELECT 1 FROM parents) AND NOT EXISTS(SELECT 1 FROM parents WHERE id=?3)",
                params![p, book, id],
                |r| r.get(0),
            )?;
            if !valid {
                return Err(Error::Invalid("父文档不存在或会产生循环"));
            }
        }
        if note_book != book {
            return Err(Error::Invalid("跨笔记本移动需先迁移关联资源"));
        }
        let count = tx.execute(
            "UPDATE notes SET parent=?,position=0,revision=revision+1,updated=unixepoch()
      WHERE id=? AND revision=?",
            params![parent, id, revision],
        )?;
        if count != 1 {
            return Err(Error::Conflict);
        }
        tx.commit()?;
        Ok(())
    }
}
