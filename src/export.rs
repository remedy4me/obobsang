use crate::{Error, Result, Store};
use rusqlite::params;
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::Write,
    path::Path,
};

pub(crate) fn write_file(output: &Path, rel: &str, bytes: &[u8]) -> Result<()> {
    let mut path = output.to_owned();
    for part in rel.split('/') {
        if matches!(part, "" | "." | "..") || part.contains(['\\', ':', '\0']) {
            return Err(Error::Invalid("无效的导出路径"));
        }
        path.push(part);
    }
    fs::create_dir_all(path.parent().ok_or(Error::Invalid("缺少输出目录"))?)?;
    let mut file = fs::File::create_new(path)?;
    file.write_all(bytes)?;
    Ok(())
}

struct Document {
    parent: Option<i64>,
    key: String,
    source: Option<String>,
    revision: i64,
}
fn destination(id: i64, docs: &HashMap<i64, Document>, book: &str) -> Result<String> {
    let mut parts = vec![];
    let mut next = Some(id);
    while let Some(row) = next {
        if parts.len() > 128 {
            return Err(Error::Invalid("文档路径过深或存在循环"));
        }
        let doc = docs.get(&row).ok_or(Error::Invalid("父文档缺失"))?;
        parts.push(doc.key.as_str());
        next = doc.parent;
    }
    parts.push(book);
    parts.reverse();
    Ok(parts.join("/"))
}

impl Store {
    // Pretty-printing a deeply nested table can more than double the
    // serialized size. The native reader accepts compact JSON, and the
    // same limit must apply both to individual files and whole notebooks.
    pub fn sy_bytes(&self, id: i64, revision: i64) -> Result<(String, Vec<u8>)> {
        self.sy_bytes_inner(id, revision, None)
    }
    fn sy_bytes_inner(
        &self,
        id: i64,
        revision: i64,
        closed_key: Option<&str>,
    ) -> Result<(String, Vec<u8>)> {
        let doc = self.document_inner(id, revision, closed_key.is_none(), closed_key)?;
        let key = doc["ID"]
            .as_str()
            .ok_or(Error::Invalid("文档缺少 ID"))?
            .to_owned();
        let bytes = serde_json::to_vec(&doc).map_err(|_| Error::Invalid("无法序列化文档"))?;
        crate::siyuan::check_size(bytes.len())?;
        Ok((key, bytes))
    }
    fn write_book(
        &self,
        book: i64,
        dir: &str,
        output: &Path,
        moved: &mut HashMap<String, String>,
        sorts: &mut HashSet<String>,
    ) -> Result<()> {
        let closed: bool = self.0.query_row(
            "SELECT closed FROM available_books WHERE id=?",
            [book],
            |r| r.get(0),
        )?;
        let mut docs = HashMap::new();
        let mut q = self.0.prepare(
            "SELECT n.id,n.revision,p.id,n.source_path,
          CASE WHEN n.structure IS NULL THEN n.source_id ELSE json_extract(ltrim(n.structure,char(65279)),'$.ID') END
   FROM main.notes n LEFT JOIN main.notes p ON p.id=n.parent AND p.trash=0
   WHERE n.book=? AND n.trash=0",
        )?;
        let entries = q
            .query_map([book], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get::<_, Option<String>>(4)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for (id, revision, parent, source, key) in entries {
            let key = match key {
                Some(key) => key,
                None if closed => crate::blocks::new_id(&self.0, &crate::blocks::stamp(&self.0)?)?,
                None => self.document(id, revision)?["ID"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
            };
            if key.is_empty() || !key.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-') {
                return Err(Error::Invalid("无效的思源文档 ID"));
            }
            docs.insert(
                id,
                Document {
                    parent,
                    key,
                    source,
                    revision,
                },
            );
        }
        for (&id, doc) in &docs {
            let target = destination(id, &docs, dir)?;
            if let Some(src) = doc.source.as_ref().and_then(|s| s.strip_suffix(".sy")) {
                moved.insert(src.to_owned(), target.clone());
            }
            let (key, payload) =
                self.sy_bytes_inner(id, doc.revision, closed.then_some(doc.key.as_str()))?;
            if key != doc.key {
                return Err(Error::Invalid("导出文档 ID 不一致"));
            }
            write_file(output, &format!("{target}.sy"), &payload)?;
        }
        let path = format!("{dir}/.siyuan/sort.json");
        if let Some(data) = crate::duplicate::order(&self.0, book, &path, |id| {
            docs.get(&id).map(|doc| doc.key.as_str())
        })? {
            write_file(output, &path, &data)?;
            sorts.insert(path);
        }
        let mut assets = crate::pdf::select(
            &self.0,
            "SELECT a.path,a.data,p.payload FROM attachments a JOIN main.notes n ON a.note=n.id
             LEFT JOIN pdf_annotations p ON p.asset=-a.id
             WHERE n.book=? AND n.trash=0 AND instr(n.structure,a.path)>0",
        )?;
        let mut rows = assets.query([book])?;
        while let Some(row) = rows.next()? {
            let path: String = row.get(0)?;
            write_file(output, &format!("{dir}/{path}"), &row.get::<_, Vec<u8>>(1)?)?;
            if let Some(data) = row.get::<_, Option<Vec<u8>>>(2)? {
                write_file(output, &format!("{dir}/{path}.sya"), &data)?;
            }
        }
        Ok(())
    }
    pub fn export_current(&self, book: i64, output: &Path) -> Result<()> {
        let tx = self.0.unchecked_transaction()?;
        let (workspace, dir): (Option<i64>, Option<String>) = tx.query_row(
            "SELECT workspace,source_path FROM available_books WHERE id=?",
            [book],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        fs::create_dir(output)?;
        let mut moved = HashMap::new();
        let mut sorts = HashSet::new();
        let order = crate::tags::order::overlay(&tx, book)?;
        let ocr = crate::ocr::export(&tx, workspace, book)?;
        if let Some(workspace) = workspace {
            let mut stmt =
                tx.prepare("SELECT id,source_path FROM available_books WHERE workspace=?")?;
            let books = stmt
                .query_map([workspace], |r| {
                    Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            let mut roots = HashSet::new();
            let removed=tx.prepare("SELECT b.source_path FROM main.books b JOIN book_flags f ON f.book=b.id WHERE b.workspace=? AND f.trashed=1")?
                .query_map([workspace],|row|row.get::<_,String>(0))?.collect::<rusqlite::Result<HashSet<_>>>()?;
            for (id, folder) in books {
                self.write_book(id, &folder, output, &mut moved, &mut sorts)?;
                roots.insert(folder);
            }
            let mut q = crate::pdf::select(
                &tx,
                "SELECT r.path,coalesce(r.edited,r.data),p.payload
                FROM current_resources r LEFT JOIN pdf_annotations p ON p.asset=r.id
                WHERE r.workspace=? AND NOT EXISTS(
                    SELECT 1 FROM resources pdf JOIN pdf_annotations a ON a.asset=pdf.id
                    WHERE pdf.workspace=r.workspace AND pdf.path=substr(r.path,1,length(r.path)-4)
                    AND r.path=pdf.path||'.sya')",
            )?;
            let mut rows = q.query([workspace])?;
            while let Some(r) = rows.next()? {
                let path: String = r.get(0)?;
                if sorts.contains(&path) {
                    continue;
                }
                if path == crate::tags::order::PATH && order.is_some() {
                    continue;
                }
                if path == "assets/ocr-texts.json" && ocr.is_some() {
                    continue;
                }
                let mut parts = path.split('/');
                let root = parts.next().unwrap_or_default();
                let section = parts.next().unwrap_or_default();
                let mut dest = path.clone();
                if removed.contains(root) && matches!(section, ".siyuan" | "assets" | "storage") {
                    continue;
                }
                if (removed.contains(root) || roots.contains(root))
                    && !matches!(section, ".siyuan" | "assets" | "storage")
                {
                    let (prefix, suffix) = path
                        .split_once("/assets/")
                        .or_else(|| path.split_once("/storage/av/"))
                        .ok_or(Error::Invalid("无法定位文档附件"))?;
                    if let Some(target) = moved.get(prefix) {
                        dest = format!("{}{}", target, &path[prefix.len()..]);
                    } else if !suffix.is_empty() {
                        continue;
                    }
                }
                // 指南将视图存于笔记本内，运行中的内核只在工作空间公共目录查找。
                if let Some((_, suffix)) = dest.split_once("/storage/av/")
                    && roots.contains(root)
                    && !dest.contains("/assets/")
                {
                    dest = format!("storage/av/{suffix}");
                }
                write_file(output, &dest, &r.get::<_, Vec<u8>>(1)?)?;
                if let Some(data) = r.get::<_, Option<Vec<u8>>>(2)? {
                    write_file(output, &format!("{dest}.sya"), &data)?;
                }
            }
        } else {
            let (name, sort, closed): (String, i64, bool) = tx.query_row(
                "SELECT name,sort,closed FROM available_books WHERE id=?",
                [book],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?;
            let folder = if let Some(path) = dir {
                path
            } else {
                let path:String=tx.query_row("SELECT strftime('%Y%m%d%H%M%S','now','localtime')||'-'||lower(substr(hex(randomblob(5)),1,7))",[],|r|r.get(0))?;
                tx.execute(
                    "UPDATE main.books SET source_path=? WHERE id=?",
                    params![path, book],
                )?;
                path
            };
            let mut config = crate::notebook::new_config(&name, sort);
            if closed {
                config = crate::notebook::replace_field(
                    std::str::from_utf8(&config).map_err(|_| Error::Invalid("无效配置"))?,
                    "closed",
                    "true",
                )?
                .1;
            }
            write_file(output, &format!("{folder}/.siyuan/conf.json"), &config)?;
            self.write_book(book, &folder, output, &mut moved, &mut sorts)?;
            if let Some(meta) = crate::notebook_document::local_metadata(&tx, book, &folder)? {
                write_file(output, &format!("{folder}/.siyuan/boxDoc.json"), &meta)?;
            }
        }
        if let Some(bytes) = order {
            write_file(output, crate::tags::order::PATH, &bytes)?;
        }
        if let Some(cache) = ocr {
            write_file(output, "assets/ocr-texts.json", &cache)?;
        }
        tx.commit()?;
        Ok(())
    }
}
