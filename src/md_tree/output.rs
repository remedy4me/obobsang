use super::*;
use crate::{Store, markdown, md_import, media};
use rusqlite::{Connection, OptionalExtension, params};
use sha2_10::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    io::Write,
    os::fd::AsRawFd,
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;
use zip::{ZipWriter, write::SimpleFileOptions};

const ZIP: Error = Error::Invalid("无法生成 Markdown 压缩包");
fn slug(title: &str) -> String {
    let mut name = String::new();
    for c in title.chars() {
        if name.len() >= 96 {
            break;
        }
        if c.is_alphanumeric() || " -_（）".contains(c) {
            name.push(c)
        } else {
            name.push('_')
        }
    }
    let s = name.trim();
    let canon = s.to_ascii_uppercase();
    if s.is_empty() {
        return "未命名".into();
    }
    if matches!(canon.as_str(), "CON" | "AUX" | "PRN" | "NUL" | "ASSETS")
        || canon.starts_with("COM")
        || canon.starts_with("LPT")
    {
        return format!("_{s}");
    }
    s.into()
}
fn relative(source: &str, target: &str) -> String {
    let mut folder = source.split('/').collect::<Vec<_>>();
    folder.pop();
    let mut dest = target.split('/').collect::<Vec<_>>();
    let common = folder.iter().zip(&dest).take_while(|(a, b)| a == b).count();
    dest.drain(..common);
    format!(
        "{}{}",
        "../".repeat(folder.len() - common),
        encode(&dest.join("/"))
    )
}

struct PageData {
    id: i64,
    doc: Value,
}
#[derive(Default)]
struct Export {
    plan: Manifest,
    assets: Vec<(i64, String)>,
    files: HashMap<(usize, i64), usize>,
    ids: HashMap<String, Option<(usize, String)>>,
    nodes: usize,
    hash: Sha256,
    docs: Vec<(String, String)>,
}
impl Export {
    fn index(&mut self, node: &Value, page: usize) -> Result<()> {
        self.nodes += 1;
        if self.nodes > 100000 {
            return Err(LARGE);
        }
        if let Some(id) = node["ID"].as_str() {
            let fragment = if node["Type"] == "NodeHeading" {
                let t = caption(node);
                if t.trim().is_empty() || t.len() > 512 {
                    String::new()
                } else {
                    format!("#{}", encode(t.trim()))
                }
            } else {
                String::new()
            };
            self.ids
                .entry(id.to_owned())
                .and_modify(|s| *s = None)
                .or_insert(Some((page, fragment)));
        }
        for child in children(node) {
            self.index(child, page)?;
        }
        Ok(())
    }
    fn file(
        &mut self,
        db: &Connection,
        page: usize,
        id: i64,
        href: &str,
        selected: Option<&BTreeSet<usize>>,
    ) -> Result<Option<String>> {
        if !href.starts_with("assets/") || href.len() > 2048 || href.chars().any(char::is_control) {
            return Ok(None);
        }
        let (src, fragment) = href.split_once('#').unwrap_or((href, ""));
        let (literal, query) = src.split_once('?').unwrap_or((src, ""));
        let mut folder = None;
        let mut terms = Vec::new();
        for term in query.split('&').filter(|v| !v.is_empty()) {
            if let Some(value) = term.strip_prefix("box=") {
                if folder.is_some() || !crate::api::valid(value) {
                    return Ok(None);
                }
                folder = Some(value);
            } else if term
                .split('=')
                .next()
                .unwrap()
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
            {
                terms.push(term)
            } else {
                return Ok(None);
            }
        }
        let key = crate::assets::unescape(literal);
        let Some(ext) = suffix(&key) else {
            return Ok(None);
        };
        if key.contains([':', '\\', '?', '#', '%', '"'])
            || key.chars().any(char::is_control)
            || key.split('/').count() != literal.split('/').count()
            || key
                .split('/')
                .any(|p| p.trim() != p || matches!(p, "" | "." | ".."))
            || literal != key && media::locate(db, id, literal, folder)?.is_some()
        {
            return Ok(None);
        }
        let Some((asset, bytes, version, false)) = media::locate(db, id, &key, folder)? else {
            return Ok(None);
        };
        if bytes == 0 || bytes > FILE {
            return Ok(None);
        }
        self.hash
            .update(format!("/{page}/{asset}/{bytes}/{version}"));
        let index = if let Some(i) = self.files.get(&(page, asset)) {
            *i
        } else {
            let i = self.plan.add(key, page, bytes)?;
            self.assets
                .push((asset, format!("assets/file-{:04}.{ext}", i + 1)));
            self.files.insert((page, asset), i);
            i
        };
        if selected.is_some_and(|s| !s.contains(&index)) {
            return Ok(None);
        }
        let mut link = relative(&self.plan.pages[page].path, &self.assets[index].1);
        if !terms.is_empty() {
            link.push('?');
            link.push_str(&terms.join("&"));
        }
        if !fragment.is_empty() {
            link.push('#');
            link.push_str(fragment);
        }
        Ok(Some(link))
    }
    fn rewrite(
        &mut self,
        db: &Connection,
        page: usize,
        id: i64,
        n: &mut Value,
        selected: Option<&BTreeSet<usize>>,
    ) -> Result<()> {
        let kind = n["Type"].as_str().unwrap_or("");
        if n.get("TableCellRich").is_some() {
            self.plan.omitted += 1;
            *n = json!({"Type":"NodeTableCell","Children":[{"Type":"NodeText","Data":"[富文本单元格]"}]});
        } else if matches!(kind, "NodeVideo" | "NodeAudio") {
            let source = media::element_source(
                n["Data"].as_str().unwrap_or(""),
                if kind == "NodeAudio" {
                    "audio"
                } else {
                    "video"
                },
            );
            if let Ok(href) = source
                && let Some(url) = self.file(db, page, id, &href, selected)?
            {
                let label = if kind == "NodeAudio" {
                    "音频"
                } else {
                    "视频"
                };
                *n = json!({"Type":"NodeTextMark","TextMarkType":"a","TextMarkAHref":url,"TextMarkTextContent":label});
            } else {
                self.plan.omitted += 1;
                *n = json!({"Type":"NodeText","Data":"[媒体]"})
            }
        } else if matches!(
            kind,
            "NodeAttributeView"
                | "NodeWidget"
                | "NodeIFrame"
                | "NodeHTMLBlock"
                | "NodeCustomBlock"
                | "NodeBlockQueryEmbed"
                | "NodeInlineHTML"
        ) {
            self.plan.omitted += 1;
            *n = json!({"Type":"NodeText","Data":"[嵌入内容]"});
        } else if let Some(target) = n["TextMarkBlockRefID"].as_str() {
            if let Some(Some((dest, fragment))) = self.ids.get(target) {
                let link =
                    relative(&self.plan.pages[page].path, &self.plan.pages[*dest].path) + fragment;
                let label = n["TextMarkTextContent"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .unwrap_or_else(|| crate::siyuan::encode_mark(&self.plan.pages[*dest].title));
                *n = json!({"Type":"NodeTextMark","TextMarkType":"a","TextMarkAHref":link,"TextMarkTextContent":label});
                self.plan.links += 1;
            } else {
                self.plan.omitted += 1;
                inert(n);
            }
        } else if n.get("TextMarkFileAnnotationRefID").is_some() || kind == "NodeFileAnnotationRef"
        {
            self.plan.omitted += 1;
            inert(n);
        } else if let Some(href) = destination(n) {
            if remote(href) && kind != "NodeImage" {
                return Ok(());
            }
            if let Some(link) = self.file(db, page, id, href, selected)? {
                set_destination(n, &link)
            } else {
                self.plan.omitted += 1;
                inert(n);
            }
        } else if let Some(nodes) = n["Children"].as_array_mut() {
            for child in nodes {
                self.rewrite(db, page, id, child, selected)?;
            }
        }
        Ok(())
    }
}
impl Store {
    fn markdown_plan(
        &self,
        id: i64,
        revision: i64,
        tree: bool,
        selected: Option<&BTreeSet<usize>>,
    ) -> Result<Export> {
        let db = &self.0;
        let (book,parent,version):(i64,Option<i64>,i64)=db.query_row(
            "SELECT n.book,n.parent,coalesce(f.version,0) FROM notes n JOIN books b ON b.id=n.book
             LEFT JOIN book_flags f ON f.book=b.id WHERE n.id=? AND n.revision=? AND n.trash=0",
            params![id,revision],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional()?.ok_or(STALE)?;
        let mut out = Export::default();
        out.hash.update(format!(
            "md-export-v1/{id}/{revision}/{tree}/{book}/{version}"
        ));
        let mut cur = parent;
        let mut seen = HashSet::new();
        while let Some(key) = cur {
            if !seen.insert(key) || seen.len() > 128 {
                return Err(STALE);
            }
            out.hash.update(key.to_le_bytes());
            cur = db
                .query_row(
                    "SELECT parent FROM notes WHERE id=? AND book=? AND trash=0",
                    params![key, book],
                    |r| r.get(0),
                )
                .optional()?
                .ok_or(STALE)?;
        }
        let mut queue = vec![(id, String::new(), 0)];
        let mut children=db.prepare("SELECT id FROM notes WHERE book=? AND parent=? AND trash=0 ORDER BY position,title,id LIMIT 501")?;
        let mut names = HashSet::new();
        let mut bytes = 0;
        let mut pages = Vec::new();
        while let Some((key, folder, depth)) = queue.pop() {
            if !seen.insert(key) || pages.len() >= 500 || depth > 32 {
                return Err(LARGE);
            }
            let note = self.get(key)?;
            let rev = note.revision;
            let title = note.title;
            let size: usize = db.query_row(
                "SELECT length(CAST(coalesce(structure,body) AS BLOB)) FROM notes WHERE id=?",
                [key],
                |r| r.get(0),
            )?;
            bytes += size;
            if bytes > 32 << 20 {
                return Err(LARGE);
            }
            let mut base = slug(&title);
            let mut seq = 1;
            while !names.insert(format!("{folder}{base}").to_lowercase()) {
                seq += 1;
                base = format!("{}-{seq}", slug(&title));
            }
            let path = format!("{folder}{base}.md");
            if path.len() > 2048 {
                return Err(LARGE);
            }
            out.hash.update(format!("/{key}/{depth}/{rev}/{path:?}"));
            let doc = if note.structured {
                self.read_document(key, rev, false)?
            } else {
                md_import::tree(db, &title, &note.body, false)?
            };
            out.index(&doc, pages.len())?;
            pages.push(PageData { id: key, doc });
            out.plan.pages.push(Page {
                title,
                path,
                depth,
                synthetic: false,
            });
            if tree {
                let keys = children
                    .query_map(params![book, key], |r| r.get::<_, i64>(0))?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                if keys.len() + queue.len() + pages.len() > 500 {
                    return Err(LARGE);
                }
                for child in keys.into_iter().rev() {
                    queue.push((child, format!("{folder}{base}/"), depth + 1));
                }
            }
        }
        let mut total = 0;
        for (page, mut item) in pages.into_iter().enumerate() {
            out.rewrite(db, page, item.id, &mut item.doc, selected)?;
            let body = markdown::render(&item.doc) + "\n";
            if body.len() > 8 << 20 {
                return Err(LARGE);
            }
            total += body.len();
            if total > 32 << 20 {
                return Err(LARGE);
            }
            out.docs.push((out.plan.pages[page].path.clone(), body));
        }
        out.plan.token = format!("{:x}", out.hash.clone().finalize());
        Ok(out)
    }
    pub fn preview_md_export(&self, id: i64, revision: i64, tree: bool) -> Result<Manifest> {
        let _tx = self.0.unchecked_transaction()?;
        Ok(self.markdown_plan(id, revision, tree, None)?.plan)
    }
    pub fn export_md_tree(
        &self,
        id: i64,
        revision: i64,
        tree: bool,
        choice: &Selection,
        output: &Path,
    ) -> Result<()> {
        if !output.is_absolute()
            || output.try_exists()?
            || output.extension().and_then(|v| v.to_str()) != Some("zip")
        {
            return Err(PATH);
        }
        let parent = output.parent().ok_or(PATH)?;
        let dir = crate::encrypted_notebook::paths::directory(parent)?;
        let base = PathBuf::from(format!("/proc/self/fd/{}", dir.as_raw_fd()));
        let _tx = self.0.unchecked_transaction()?;
        let wanted = choice.files.iter().copied().collect();
        let plan = self.markdown_plan(id, revision, tree, Some(&wanted))?;
        let selected = plan.plan.selected(choice)?;
        let mut zip = ZipWriter::new(NamedTempFile::new_in(&base)?);
        let options =
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        for (name, text) in plan.docs {
            zip.start_file(name, options).map_err(|_| ZIP)?;
            zip.write_all(text.as_bytes())?;
        }
        for i in selected {
            let (asset, name) = &plan.assets[i];
            zip.start_file(name, options).map_err(|_| ZIP)?;
            let bytes = self.asset_bytes(*asset)?;
            if bytes.len() != plan.plan.files[i].bytes {
                return Err(STALE);
            }
            zip.write_all(&bytes)?;
        }
        let file = zip.finish().map_err(|_| ZIP)?;
        file.as_file().sync_all()?;
        file.persist_noclobber(base.join(output.file_name().ok_or(PATH)?))
            .map_err(|e| e.error)?;
        Ok(())
    }
}
