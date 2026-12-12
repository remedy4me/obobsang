use super::{
    INVALID,
    archive::{self, Output},
    ids, object,
};
use crate::{Error, Result, Store, api, notebook};
use pulldown_cmark::{Event, Parser, Tag};
use regex::Regex;
use rusqlite::{Connection, OptionalExtension};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    path::Path,
    sync::LazyLock,
};

const DUP: Error = Error::Invalid("选中的文档包含重复的块 ID 或同名的不同资源，请先消除歧义");
const MISSING: Error = Error::Invalid("引用的本地资源或数据库缺失、路径不明确或格式不支持");
const MANY: Error = Error::Invalid("导出内容过多，请选择较小的文档树");

#[derive(Default)]
struct Links {
    files: BTreeSet<String>,
    databases: BTreeSet<String>,
    explicit_box: Option<String>,
}
impl Links {
    fn link(&mut self, raw: &str) -> Result<()> {
        if raw.len() > 16 * 1024 {
            return Err(MISSING);
        }
        let text = crate::siyuan::decode_entities(raw);
        let rel = text
            .trim()
            .trim_start_matches("./")
            .split(['?', '#'])
            .next()
            .unwrap_or_default();
        let rel = rel
            .strip_prefix("/emojis/")
            .map(|s| format!("emojis/{s}"))
            .unwrap_or_else(|| rel.to_string());
        if rel.starts_with("assets/") || rel.starts_with("emojis/") {
            if rel.len() > 3300
                || rel.ends_with(".sy")
                || rel == "assets/ocr-texts.json"
                || !rel.split('/').all(archive::component)
                || self.files.len() >= archive::COUNT
            {
                return Err(MISSING);
            }
            if let Some((_, query)) = text.split_once('?') {
                for (key, value) in url::form_urlencoded::parse(
                    query.split('#').next().unwrap_or_default().as_bytes(),
                ) {
                    if key == "box"
                        && (!api::valid(&value)
                            || self
                                .explicit_box
                                .replace(value.to_string())
                                .is_some_and(|old| old != value))
                    {
                        return Err(MISSING);
                    }
                }
            }
            self.files.insert(rel);
        }
        Ok(())
    }
    fn database(&mut self, id: &str) -> Result<()> {
        if !api::valid(id) || self.databases.len() > 4096 {
            return Err(MISSING);
        }
        self.databases.insert(id.into());
        Ok(())
    }
    fn markup(&mut self, s: &str) -> Result<()> {
        static URL: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(
            r#"(?i)(?:\b(?:src|href|poster)\s*=\s*|url\(\s*)(?:"([^"]+)"|'([^']+)'|([^\s)>]+))"#).unwrap()
        });
        let text = crate::siyuan::decode_entities(s);
        for parts in URL.captures_iter(&text) {
            if let Some(url) = parts.iter().skip(1).flatten().next() {
                self.link(url.as_str())?
            }
        }
        Ok(())
    }
    fn rich(&mut self, source: &Value) -> Result<()> {
        let Some(text) = source["content"].as_str() else {
            return Ok(());
        };
        match source["format"].as_str() {
            Some("kramdown") => {
                for event in Parser::new(text) {
                    match event {
                        Event::Start(Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. }) => {
                            self.link(&dest_url)?
                        }
                        Event::Html(s) | Event::InlineHtml(s) => self.markup(&s)?,
                        _ => (),
                    }
                }
            }
            Some("inline-ast") => {
                crate::unique_json::check(text)?;
                let nodes: Vec<Value> = serde_json::from_str(text).map_err(|_| MISSING)?;
                for node in nodes {
                    self.node(&node)?
                }
            }
            _ => return Err(MISSING),
        }
        Ok(())
    }
    fn node(&mut self, v: &Value) -> Result<()> {
        let kind = v["Type"].as_str().unwrap_or_default();
        let data = v["Data"].as_str().unwrap_or_default();
        match kind {
            "NodeAttributeView" => self.database(v["AttributeViewID"].as_str().ok_or(MISSING)?)?,
            "NodeLinkDest" => self.link(data)?,
            "NodeTableCell" if v["TableCellRich"]["format"] == "kramdown" => {
                self.rich(&v["TableCellRich"])?
            }

            "NodeFileAnnotationRefID" | "NodeTextMark" => {
                if let Some(url) = v["TextMarkAHref"].as_str() {
                    self.link(url)?
                }
                let annotation = if kind == "NodeFileAnnotationRefID" {
                    data
                } else {
                    v["TextMarkFileAnnotationRefID"]
                        .as_str()
                        .unwrap_or_default()
                };
                if let Some((p, _)) = annotation.rsplit_once('/') {
                    self.link(p)?
                }
            }
            "NodeEmojiImg" | "NodeVideo" | "NodeAudio" | "NodeHTMLBlock" | "NodeInlineHTML"
            | "NodeIFrame" | "NodeWidget" => self.markup(data)?,
            _ => (),
        }
        if let Some(props) = v["Properties"].as_object() {
            for (key, val) in props {
                if let Some(s) = val.as_str() {
                    if key == "custom-avs" {
                        for id in s.split(',').map(str::trim).filter(|x| !x.is_empty()) {
                            self.database(id)?
                        }
                    } else if key == "title-img" {
                        self.markup(s)?
                    } else if key == "data-assets" || key.starts_with("custom-data-assets") {
                        self.link(s)?
                    }
                }
            }
        }
        if let Some(children) = v["Children"].as_array() {
            for child in children {
                self.node(child)?
            }
        }
        Ok(())
    }
    fn av(&mut self, v: &Value) -> Result<()> {
        if let Some(obj) = v.as_object() {
            if v["Type"].as_str().is_some() {
                return self.node(v);
            }
            if let Some(id) = v["key"]["relation"]["avID"].as_str() {
                self.database(id)?
            }
            for key in ["text", "block"] {
                self.rich(&v[key]["rich"])?;
            }
            if let Some(s) = v["url"]["content"].as_str() {
                self.link(s)?
            }
            if let Some(assets) = v["mAsset"].as_array() {
                for a in assets {
                    if let Some(s) = a["content"].as_str() {
                        self.link(s)?
                    }
                }
            }
            for child in obj.values() {
                self.av(child)?
            }
        } else if let Some(arr) = v.as_array() {
            for child in arr {
                self.av(child)?
            }
        }
        Ok(())
    }
}

struct Transfer<'a> {
    db: &'a Connection,
    zip: Output,
    folder: String,
    workspace: Option<i64>,
    sent: BTreeMap<String, i64>,
    av: BTreeSet<String>,
}
impl Transfer<'_> {
    fn resource_id(&self, path: &str) -> Result<Option<i64>> {
        Ok(self
            .db
            .prepare_cached("SELECT id FROM current_resources WHERE workspace=? AND path=?")?
            .query_row((self.workspace, path), |r| r.get(0))
            .optional()?)
    }
    fn resolve(&self, path: &str, note: Option<i64>, source: Option<&str>) -> Result<Option<i64>> {
        if let Some(note) = note {
            if let Some(id) = self
                .db
                .prepare_cached("SELECT -id FROM attachments WHERE note=? AND path=?")?
                .query_row((note, path), |r| r.get(0))
                .optional()?
            {
                return Ok(Some(id));
            }
            if let Some(dir) = source.and_then(|p| p.strip_suffix(".sy"))
                && let Some(id) = self.resource_id(&format!("{dir}/{path}"))?
            {
                return Ok(Some(id));
            }
        }
        let local = self.resource_id(&format!("{}/{path}", self.folder))?;
        let global = self.resource_id(path)?;
        if note.is_none() && local.is_some() && global.is_some() {
            return Err(DUP);
        }
        Ok(local.or(global))
    }
    fn data(&self, id: i64) -> Result<Vec<u8>> {
        Ok(self
            .db
            .prepare_cached(
                "SELECT coalesce(edited,data) FROM current_resources WHERE id=?1
             UNION ALL SELECT data FROM attachments WHERE id=-?1",
            )?
            .query_row([id], |r| r.get(0))?)
    }
    fn files(&mut self, links: Links, note: Option<i64>, source: Option<&str>) -> Result<()> {
        if links.explicit_box.is_some_and(|id| id != self.folder) {
            return Err(Error::Invalid("附件明确指向其他笔记本，无法安全导出"));
        }
        self.av.extend(links.databases);
        if self.av.len() > 4096 {
            return Err(MANY);
        }
        for raw in links.files {
            let decoded = crate::assets::unescape(&raw);
            if !decoded.split('/').all(archive::component) || decoded.contains(['?', '#']) {
                return Err(MISSING);
            }
            let exact = self.resolve(&raw, note, source)?;
            let (path, id) = if decoded != raw {
                match (exact, self.resolve(&decoded, note, source)?) {
                    (Some(_), Some(_)) => return Err(DUP),
                    (None, Some(id)) => (decoded, id),
                    (Some(id), None) => (raw, id),
                    _ => return Err(MISSING),
                }
            } else {
                (raw, exact.ok_or(MISSING)?)
            };
            if let Some(old) = self.sent.insert(path.clone(), id) {
                if old != id {
                    return Err(DUP);
                }
                continue;
            }
            self.zip.add(&path, &self.data(id)?)?;
            if path.to_ascii_lowercase().ends_with(".pdf") {
                let companion=crate::pdf::select(self.db,"SELECT payload FROM pdf_annotations WHERE asset=?1
                    UNION ALL SELECT s.data FROM current_resources p JOIN current_resources s ON p.workspace=s.workspace AND s.path=p.path||'.sya' WHERE p.id=?1 LIMIT 1")?
                    .query_row([id],|r|r.get::<_,Vec<u8>>(0)).optional()?;
                if let Some(bytes) = companion {
                    self.zip.add(&format!("{path}.sya"), &bytes)?
                }
            }
        }
        Ok(())
    }
    fn databases(&mut self) -> Result<()> {
        let mut seen = BTreeSet::new();
        while let Some(id) = self.av.pop_first() {
            if !seen.insert(id.clone()) {
                continue;
            }
            if seen.len() > 4096 {
                return Err(MANY);
            }
            let path = format!("storage/av/{id}.json");
            let key = self.resolve(&path, None, None)?.ok_or(MISSING)?;
            let bytes = self.data(key)?;
            if bytes.len() > 64 * 1024 * 1024 {
                return Err(MANY);
            }
            let av = object(&bytes)?;
            if av["id"] != id {
                return Err(MISSING);
            }
            let mut links = Links::default();
            links.av(&av)?;
            self.files(links, None, None)?;
            self.zip.add(&path, &bytes)?;
        }
        Ok(())
    }
    fn metadata(&mut self, book: i64, name: &str) -> Result<()> {
        let mut config = object(&notebook::new_config(name, 0))?;
        if let Some(id) = self.resource_id(&format!("{}/.siyuan/conf.json", self.folder))? {
            let original = object(&self.data(id)?)?;
            for key in [
                "icon",
                "refCreateSavePath",
                "docCreateSavePath",
                "docCreateTemplatePath",
                "dailyNoteSavePath",
                "dailyNoteTemplatePath",
                "sortMode",
            ] {
                if let Some(v) = original.get(key) {
                    if (key == "sortMode" && !v.is_i64()) || (key != "sortMode" && !v.is_string()) {
                        return Err(INVALID);
                    }
                    config[key] = v.clone();
                }
            }
        }
        config["closed"] = json!(true);
        self.zip
            .add(".siyuan/conf.json", config.to_string().as_bytes())?;
        if let Some(meta) = crate::notebook_document::local_metadata(self.db, book, &self.folder)? {
            self.zip.add(".siyuan/boxDoc.json", &meta)?;
        }
        Ok(())
    }
}

impl Store {
    /// Optional selection is (local note ID, expected revision). A selected
    /// document is a root of its own archive, without notebook metadata.
    pub fn export_sy_package(
        &self,
        book: i64,
        selection: Option<(i64, i64)>,
        path: &Path,
    ) -> Result<()> {
        let tx = self.0.unchecked_transaction()?;
        let (name, workspace, folder): (String, Option<i64>, Option<String>) = tx.query_row(
            "SELECT name,workspace,source_path FROM books WHERE id=?",
            [book],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        let mut stack = vec![];
        let label = if let Some((id, revision)) = selection {
            let note = self.get(id)?;
            if note.book != book || note.trash || note.revision != revision {
                return Err(Error::Conflict);
            }
            if notebook::document_book(&tx, id)?.is_some() {
                return Err(Error::Invalid("请使用整本导出以包含笔记本文档"));
            }
            stack.push((id, String::new(), 0));
            note.title
        } else {
            name.clone()
        };
        let mut transfer = Transfer {
            db: &tx,
            folder: folder.unwrap_or_default(),
            workspace,
            zip: Output::new(path, &label)?,
            sent: BTreeMap::new(),
            av: BTreeSet::new(),
        };
        let mut order = BTreeMap::new();
        let mut all = HashSet::new();
        {
            let mut children = tx.prepare(
                "SELECT id FROM notes WHERE book=? AND parent=? AND trash=0 ORDER BY position,id LIMIT 32769"
            )?;
            let mut detail = tx.prepare(
                "SELECT revision,source_path,position FROM notes WHERE id=? AND book=? AND trash=0",
            )?;
            if selection.is_none() {
                transfer.metadata(book, &name)?;
                let mut roots = tx.prepare(
                    "SELECT n.id FROM notes n LEFT JOIN notes p ON p.id=n.parent AND p.trash=0
                     WHERE n.book=? AND n.trash=0 AND p.id IS NULL ORDER BY n.position,n.id LIMIT 32769"
                )?;
                for id in roots.query_map([book], |r| r.get(0))? {
                    stack.push((id?, String::new(), 0))
                }
            }
            while let Some((row, dir, depth)) = stack.pop() {
                if depth > 128 || order.len() + stack.len() >= archive::COUNT {
                    return Err(MANY);
                }
                let (revision, source, position): (i64, Option<String>, i64) =
                    detail.query_row((row, book), |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
                let root = self.document(row, revision)?;
                let key = root["ID"]
                    .as_str()
                    .filter(|id| api::valid(id))
                    .ok_or(INVALID)?;
                let mut seen = HashSet::new();
                ids(&root, &mut seen)?;
                if all.len() + seen.len() > 1_000_000 {
                    return Err(MANY);
                }
                if seen.into_iter().any(|id| !all.insert(id.to_owned())) {
                    return Err(DUP);
                }
                let mut links = Links::default();
                links.node(&root)?;
                links.rich(&root["DocumentTitle"])?;
                transfer.files(links, Some(row), source.as_deref())?;
                let target = format!("{dir}{key}");
                let raw = root.to_string();
                crate::siyuan::check_size(raw.len())?;
                transfer.zip.add(&format!("{target}.sy"), raw.as_bytes())?;
                order.insert(key.to_string(), position);
                for child in children.query_map((book, row), |r| r.get(0))? {
                    if stack.len() + order.len() >= archive::COUNT {
                        return Err(MANY);
                    }
                    stack.push((child?, format!("{target}/"), depth + 1));
                }
            }
        }
        if selection.is_none()
            && order.len()
                != tx.query_row(
                    "SELECT count(*) FROM notes WHERE book=? AND trash=0",
                    [book],
                    |r| r.get::<_, usize>(0),
                )?
        {
            return Err(INVALID);
        }
        order.retain(|_, v| *v != i64::MAX);
        if !order.is_empty() {
            transfer
                .zip
                .add(".siyuan/sort.json", json!(order).to_string().as_bytes())?
        }
        transfer.databases()?;
        let file = transfer.zip.finish()?;
        tx.commit()?;
        file.persist_noclobber(path).map_err(|e| e.error)?;
        Ok(())
    }
}
