use crate::{Error, Result, Store};
use rusqlite::params;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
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

// Automatic snapshots use the same projection as manual export, but stream
// to the encryptor instead of writing any plaintext into a temporary tree.
pub(crate) enum Target<'a> {
    Directory(&'a Path),
    #[cfg(target_os = "linux")]
    Stream(&'a mut dyn FnMut(&str, &[u8]) -> Result<()>),
}

impl Target<'_> {
    fn write(&mut self, path: &str, bytes: &[u8]) -> Result<()> {
        match self {
            Self::Directory(dir) => write_file(dir, path, bytes),
            #[cfg(target_os = "linux")]
            Self::Stream(write) => write(path, bytes),
        }
    }
    fn readonly(&self) -> bool {
        !matches!(self, Self::Directory(_))
    }
}

struct Document {
    plain: bool,
    parent: Option<i64>,
    key: String,
    source: Option<String>,
    revision: i64,
}
fn destination(id: i64, docs: &BTreeMap<i64, Document>, book: &str) -> Result<String> {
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
        output: &mut Target<'_>,
        moved: &mut HashMap<String, String>,
        sorts: &mut HashSet<String>,
    ) -> Result<()> {
        let closed: bool = self.0.query_row(
            "SELECT closed FROM available_books WHERE id=?",
            [book],
            |r| r.get(0),
        )?;
        let mut docs = BTreeMap::new();
        let mut q = self.0.prepare(
            "SELECT n.id,n.revision,p.id,n.source_path,
          CASE WHEN n.structure IS NULL THEN n.source_id ELSE json_extract(ltrim(n.structure,char(65279)),'$.ID') END,n.structure IS NULL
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
                    r.get::<_, bool>(5)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for (id, revision, parent, source, key, plain) in entries {
            let key = match key {
                Some(key) => key,
                None if output.readonly() => stable_id(dir, id, 0),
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
                    plain,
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
            let (key, payload) = if output.readonly() && doc.plain {
                (doc.key.clone(), self.project_plain(dir, id, &doc.key)?)
            } else {
                self.sy_bytes_inner(id, doc.revision, closed.then_some(doc.key.as_str()))?
            };
            if key != doc.key {
                return Err(Error::Invalid("导出文档 ID 不一致"));
            }
            output.write(&format!("{target}.sy"), &payload)?;
        }
        let path = format!("{dir}/.siyuan/sort.json");
        if let Some(data) = crate::duplicate::order(&self.0, book, &path, |id| {
            docs.get(&id).map(|doc| doc.key.as_str())
        })? {
            output.write(&path, &data)?;
            sorts.insert(path);
        }
        let mut assets = crate::pdf::select(
            &self.0,
            "SELECT a.path,a.data,p.payload,
                    CASE WHEN instr(n.structure,a.path)=0 THEN n.structure END
             FROM attachments a JOIN main.notes n ON a.note=n.id
             LEFT JOIN pdf_annotations p ON p.asset=-a.id
             WHERE n.book=? AND n.trash=0 AND (instr(n.structure,a.path)>0 OR instr(n.structure,'%')>0)",
        )?;
        let mut rows = assets.query([book])?;
        while let Some(row) = rows.next()? {
            let path: String = row.get(0)?;
            // Time links to renamed attachments can be the only surviving
            // reference. Their non-ASCII path components are percent-encoded.
            if let Some(raw) = row.get::<_, Option<String>>(3)?
                && !crate::assets::unescape(&raw).contains(&path)
            {
                continue;
            }
            output.write(&format!("{dir}/{path}"), &row.get::<_, Vec<u8>>(1)?)?;
            if let Some(data) = row.get::<_, Option<Vec<u8>>>(2)? {
                output.write(&format!("{dir}/{path}.sya"), &data)?;
            }
        }
        Ok(())
    }
    pub fn export_current(&self, book: i64, output: &Path) -> Result<()> {
        let tx = self.0.unchecked_transaction()?;
        self.export_contents(book, &mut Target::Directory(output))?;
        tx.commit()?;
        Ok(())
    }

    // Caller owns one consistent SQLite transaction throughout enumeration.
    pub(crate) fn export_contents(&self, book: i64, output: &mut Target<'_>) -> Result<()> {
        let tx = &self.0;
        let (workspace, dir): (Option<i64>, Option<String>) = tx.query_row(
            "SELECT workspace,source_path FROM available_books WHERE id=?",
            [book],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        match output {
            Target::Directory(dir) => fs::create_dir(dir)?,
            #[cfg(target_os = "linux")]
            Target::Stream(_) => (),
        }
        let mut moved = HashMap::new();
        let mut sorts = HashSet::new();
        let order = crate::tags::order::overlay(tx, book)?;
        let pins = crate::api::write::renderer_nav::overlay(tx, workspace, dir.as_deref())?;
        let ocr = crate::ocr::export(tx, workspace, book)?;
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
            let retained = crate::assets::retained(tx, book, Some(workspace))?;
            let mut q = crate::pdf::select(
                tx,
                "SELECT r.path,coalesce(r.edited,r.data),p.payload,r.id
                FROM current_resources r LEFT JOIN pdf_annotations p ON p.asset=r.id
                WHERE r.workspace=? AND NOT EXISTS(
                    SELECT 1 FROM resources pdf JOIN pdf_annotations a ON a.asset=pdf.id
                    WHERE pdf.workspace=r.workspace AND pdf.path=substr(r.path,1,length(r.path)-4)
                    AND r.path=pdf.path||'.sya')",
            )?;
            let mut rows = q.query([workspace])?;
            while let Some(r) = rows.next()? {
                let path: String = r.get(0)?;
                if sorts.contains(&path) || retained.contains(&r.get::<_, i64>(3)?) {
                    continue;
                }
                if path == crate::workspace::PINS && pins.is_some() {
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
                output.write(&dest, &r.get::<_, Vec<u8>>(1)?)?;
                if let Some(data) = r.get::<_, Option<Vec<u8>>>(2)? {
                    output.write(&format!("{dest}.sya"), &data)?;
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
            } else if output.readonly() {
                return Err(Error::Invalid("缺少稳定的笔记本目录 ID"));
            } else {
                let path:String=tx.query_row("SELECT strftime('%Y%m%d%H%M%S','now','localtime')||'-'||lower(substr(hex(randomblob(5)),1,7))",[],|r|r.get(0))?;
                tx.execute(
                    "UPDATE main.books SET source_path=? WHERE id=?",
                    params![path, book],
                )?;
                path
            };
            let mut config = crate::notebook::new_config(&name, sort);
            let icon = crate::notebook::local_icon(tx, book)?;
            if !icon.is_empty() {
                config = crate::notebook::replace_field(
                    std::str::from_utf8(&config).map_err(|_| Error::Invalid("无效配置"))?,
                    "icon",
                    &serde_json::Value::from(icon).to_string(),
                )?
                .1;
            }
            if closed {
                config = crate::notebook::replace_field(
                    std::str::from_utf8(&config).map_err(|_| Error::Invalid("无效配置"))?,
                    "closed",
                    "true",
                )?
                .1;
            }
            output.write(&format!("{folder}/.siyuan/conf.json"), &config)?;
            self.write_book(book, &folder, output, &mut moved, &mut sorts)?;
            if let Some(meta) = crate::notebook_document::local_metadata(tx, book, &folder)? {
                output.write(&format!("{folder}/.siyuan/boxDoc.json"), &meta)?;
            }
        }
        if let Some(bytes) = pins {
            output.write(crate::workspace::PINS, &bytes)?;
        }
        if let Some(bytes) = order {
            output.write(crate::tags::order::PATH, &bytes)?;
        }
        if let Some(cache) = ocr {
            output.write("assets/ocr-texts.json", &cache)?;
        }
        Ok(())
    }

    // Normal export materializes a plain draft in the user's profile. A
    // read-only backup must never do this. Stable IDs keep successive
    // snapshots comparable while the source remains unstructured.
    fn project_plain(&self, folder: &str, id: i64, key: &str) -> Result<Vec<u8>> {
        use serde_json::json;
        let (title, body, stamp): (String, String, String) = self.0.query_row(
            "SELECT title,body,strftime('%Y%m%d%H%M%S',updated,'unixepoch','localtime')
             FROM main.notes WHERE id=? AND structure IS NULL AND trash=0",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        let mut paragraphs = vec![];
        for (i, text) in body.split("\n\n").enumerate() {
            if i >= 50000 {
                return Err(Error::Invalid("段落过多"));
            }
            let block = stable_id(folder, id, i + 1);
            paragraphs.push(json!({"ID":block,"Type":"NodeParagraph",
                "Properties":{"id":block,"updated":stamp},"Children":[{"Type":"NodeText","Data":text}]}));
        }
        let mut root = json!({"ID":key,"Type":"NodeDocument","Spec":"2",
            "Properties":{"id":key,"type":"doc","updated":stamp},"Children":paragraphs});
        crate::siyuan::write_title(&mut root, &title)?;
        let bytes = serde_json::to_vec(&root).map_err(|_| Error::Invalid("无法序列化文档"))?;
        crate::siyuan::check_size(bytes.len())?;
        Ok(bytes)
    }
}

fn stable_id(folder: &str, note: i64, part: usize) -> String {
    let seed = uuid::Uuid::new_v5(
        &uuid::Uuid::NAMESPACE_OID,
        format!("obobsang-plain-v1/{folder}/{note}/{part}").as_bytes(),
    );
    let stamp = folder
        .get(..14)
        .filter(|s| s.bytes().all(|c| c.is_ascii_digit()))
        .unwrap_or("20000101000000");
    let mut n = seed.as_u128();
    let mut key = format!("{stamp}-");
    for _ in 0..7 {
        key.push(b"0123456789abcdefghijklmnopqrstuvwxyz"[(n % 36) as usize] as char);
        n /= 36;
    }
    key
}
