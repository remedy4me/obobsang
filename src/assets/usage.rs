//! Inventory of asset references in the imported copy. This is not
//! deletion authorization: external files and executable plugins are out of scope.
use crate::{Error, Result, Store};
use pulldown_cmark::{Event, Parser, Tag};
use regex::Regex;
use rusqlite::{Connection, params};
use serde::Serialize;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::LazyLock,
};

#[derive(Serialize, Debug)]
pub struct AssetUsage {
    pub id: i64,
    pub path: String,
    pub bytes: i64,
    pub status: &'static str,
    pub reason: String,
    pub note: Option<i64>,
    pub token: Option<String>,
}
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct Missing {
    pub path: String,
    pub note: i64,
    pub block: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct AssetReport {
    pub files: Vec<AssetUsage>,
    pub missing: Vec<Missing>,
    pub incomplete: Option<&'static str>,
}

#[derive(Clone, Copy)]
struct Scope<'a> {
    note: Option<i64>,
    book: Option<&'a str>,
    document: Option<&'a str>,
    reason: &'a str,
    block: Option<&'a str>,
}

#[derive(Default)]
struct Scan {
    files: Vec<AssetUsage>,
    missing: BTreeSet<Missing>,
    views: BTreeMap<String, BTreeSet<(i64, String)>>,
    missing_bytes: usize,
    resolved: BTreeSet<String>,
    owners: Vec<Option<i64>>,
    names: BTreeMap<String, Vec<usize>>,
    lengths: BTreeSet<usize>,
    incomplete: Option<&'static str>,
}

// Keep literal percent signs as a separate candidate: older workspaces can
// contain both a literal "a%20b" and a file named "a b".
pub(crate) fn unescape(raw: &str) -> String {
    let mut bytes = Vec::with_capacity(raw.len());
    let mut rest = raw.as_bytes();
    while let Some((&b, tail)) = rest.split_first() {
        if b == b'%'
            && tail.len() >= 2
            && let Some(hi) = (tail[0] as char).to_digit(16)
            && let Some(lo) = (tail[1] as char).to_digit(16)
        {
            bytes.push((hi * 16 + lo) as u8);
            rest = &tail[2..];
        } else {
            bytes.push(b);
            rest = tail;
        }
    }
    String::from_utf8(bytes).unwrap_or_else(|_| raw.to_owned())
}

fn clean(raw: &str) -> String {
    let mut parts = Vec::new();
    for part in raw.split('/') {
        match part {
            "" | "." => (),
            ".." => {
                parts.pop();
            }
            _ => parts.push(part),
        }
    }
    parts.join("/")
}

impl Scan {
    fn add(&mut self, id: i64, path: String, bytes: i64, owner: Option<i64>) {
        let start = if path.starts_with("assets/") {
            0
        } else if let Some(i) = path.find("/assets/") {
            i + 1
        } else {
            return;
        };
        let alias = path[start..].to_lowercase();
        self.lengths.insert(alias.len());
        self.names.entry(alias).or_default().push(self.files.len());
        self.owners.push(owner);
        self.files.push(AssetUsage {
            id,
            path,
            bytes,
            status: "unused",
            reason: "已扫描的本地内容中未发现引用".into(),
            note: None,
            token: None,
        });
    }

    fn mark(&mut self, i: usize, scope: &Scope, confirmed: bool) {
        let asset = &mut self.files[i];
        if asset.status == "referenced" || (!confirmed && asset.status == "uncertain") {
            return;
        }
        asset.note = scope.note;
        asset.status = if confirmed { "referenced" } else { "uncertain" };
        asset.reason = if confirmed {
            scope.reason.to_owned()
        } else {
            format!("{}中存在可能的引用，路径或格式有歧义", scope.reason)
        };
    }

    // Mirror Store::assets ordering. References from a template or AV lack a
    // document scope, so duplicate destinations cannot be disambiguated.
    fn candidates(&self, path: &str, scope: &Scope) -> Vec<(usize, bool)> {
        let Some(group) = self.names.get(&path.to_lowercase()) else {
            return vec![];
        };
        let mut winner = None;
        let mut mixed_case = false;
        for &i in group {
            let file = &self.files[i].path;
            let Some(prefix) = file.strip_suffix(path) else {
                mixed_case = true;
                continue;
            };
            let rank = if let Some(owner) = self.owners[i] {
                if scope.note != Some(owner) {
                    continue;
                }
                4
            } else if prefix.is_empty() {
                1
            } else if prefix.strip_suffix('/') == scope.document {
                3
            } else if prefix.strip_suffix('/') == scope.book {
                2
            } else {
                continue;
            };
            if winner.is_none_or(|(old, _)| rank > old) {
                winner = Some((rank, i));
            }
        }
        if let Some((_, i)) = winner
            && !mixed_case
            && (scope.note.is_some() || group.len() == 1)
        {
            return vec![(i, true)];
        }
        group.iter().map(|&i| (i, false)).collect()
    }

    fn missing_link(&mut self, path: &str, note: i64, block: Option<&str>) {
        let bytes = path.len().saturating_add(block.map_or(0, str::len));
        if bytes > 8192
            || self.missing.len() >= 50000
            || self.missing_bytes.saturating_add(bytes) > 16 * 1024 * 1024
        {
            self.incomplete = Some("缺失附件位置过多或路径过长");
            return;
        }
        if self.missing.insert(Missing {
            note,
            block: block.map(str::to_owned),
            path: path.into(),
        }) {
            self.missing_bytes += bytes;
        }
    }

    fn link(&mut self, raw: &str, scope: &Scope) {
        let raw = raw.trim().split(['?', '#']).next().unwrap_or_default();
        if raw.starts_with("//") || raw.contains(':') {
            return;
        }
        let literal = clean(raw);
        let decoded_path = unescape(raw);
        let directory = matches!(decoded_path.rsplit('/').next(), Some("" | "." | ".."));
        let decoded = clean(&decoded_path);
        // A link may target a directory, including package directories.
        if directory || decoded.ends_with(".rtfd") {
            let prefix = format!("{}/", decoded.to_lowercase());
            let matches: Vec<_> = self
                .names
                .range(prefix.clone()..)
                .take_while(|(path, _)| path.starts_with(&prefix))
                .flat_map(|(_, group)| group.iter().copied())
                .collect();
            for i in matches {
                self.mark(i, scope, false);
            }
        }
        let mut hits = self.candidates(&literal, scope);
        if literal != decoded {
            hits.extend(self.candidates(&decoded, scope));
        }
        if hits.is_empty() {
            if scope.reason == "笔记"
                && let Some(note) = scope.note
                && decoded.starts_with("assets/")
                && !directory
                && !raw.contains('\\')
                && !decoded.ends_with(".rtfd")
                && !decoded
                    .to_lowercase()
                    .rsplit_once(".pdf/")
                    .is_some_and(|(_, id)| crate::api::valid(id))
            {
                self.missing_link(&decoded, note, scope.block);
            }
            self.possible(raw, scope);
            return;
        }
        let unique = hits.len() == 1;
        for (i, exact) in hits {
            self.mark(i, scope, unique && exact)
        }
    }

    // Unknown fields, plain mentions and partially structured references must
    // not turn a possible match into a proven unused file.
    fn possible(&mut self, text: &str, scope: &Scope) {
        if !text.contains('/') && !text.contains('%') && !text.contains('\\') {
            return;
        }
        let text = text.replace("&amp;", "&").replace('\\', "/").to_lowercase();
        let decoded = unescape(&text).to_lowercase();
        for form in [&text, &decoded] {
            for (n, _) in form.match_indices("assets/") {
                let tail = &form[n..];
                let matched: Vec<usize> = self
                    .lengths
                    .range(..=tail.len())
                    .filter_map(|&len| tail.get(..len))
                    .filter_map(|alias| self.names.get(alias))
                    .flatten()
                    .copied()
                    .collect();
                for i in matched {
                    self.mark(i, scope, false);
                }
            }
            if decoded == text {
                break;
            }
        }
    }

    fn markup(&mut self, text: &str, scope: &Scope) {
        static URL: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(
            r#"(?i)(?:\b(?:src|href|poster)\s*=\s*|url\(\s*)(?:"([^"]+)"|'([^']+)'|([^\s)>]+))"#).unwrap()
        });
        let text = crate::siyuan::decode_entities(text);
        for parts in URL.captures_iter(&text) {
            if let Some(url) = parts.iter().skip(1).flatten().next() {
                self.link(url.as_str(), scope);
            }
        }
        self.possible(&text, scope);
    }

    fn node(&mut self, value: &Value, scope: &Scope, av_asset: bool) {
        if let Some(items) = value.as_array() {
            for child in items {
                self.node(child, scope, av_asset)
            }
        } else if let Some(obj) = value.as_object() {
            let kind = value["Type"].as_str().unwrap_or("");
            let scope = &Scope {
                block: value["ID"]
                    .as_str()
                    .filter(|id| !id.is_empty())
                    .or(scope.block),
                ..*scope
            };
            if kind == "NodeAttributeView"
                && scope.reason == "笔记"
                && let (Some(note), Some(block), Some(id)) =
                    (scope.note, scope.block, value["AttributeViewID"].as_str())
            {
                if id.len() > 255 || block.len() > 255 {
                    self.incomplete = Some("数据库标识过长");
                    return;
                }
                self.views
                    .entry(id.to_owned())
                    .or_default()
                    .insert((note, block.to_owned()));
            }
            if let Some(raw) = crate::rich_table::source(value) {
                self.markdown(raw, scope);
            }
            for (field, child) in obj {
                let Some(text) = child.as_str() else {
                    self.node(child, scope, matches!(field.as_str(), "mAsset" | "url"));
                    continue;
                };
                match field.as_str() {
                    "Data" if kind == "NodeLinkDest" => self.link(text, scope),
                    "TextMarkAHref" | "custom-sy-live-photo-video" => self.link(text, scope),
                    "Data"
                        if matches!(
                            kind,
                            "NodeVideo"
                                | "NodeAudio"
                                | "NodeHTMLBlock"
                                | "NodeInlineHTML"
                                | "NodeIFrame"
                                | "NodeWidget"
                        ) =>
                    {
                        self.markup(text, scope)
                    }
                    "TextMarkFileAnnotationRefID" | "Data"
                        if field == "TextMarkFileAnnotationRefID"
                            || kind == "NodeFileAnnotationRefID" =>
                    {
                        if let Some((path, _)) = text.rsplit_once('/') {
                            self.link(path, scope);
                        }
                        self.possible(text, scope);
                    }
                    "content" if av_asset => self.link(text, scope),
                    "title-img" if text.starts_with("assets/") => self.link(text, scope),
                    "title-img" => self.markup(text, scope),
                    key if key == "data-assets" || key.starts_with("custom-data-assets") => {
                        if text.matches("assets/").count() > 1 {
                            for path in text.split(|c: char| c.is_whitespace() || c == ',') {
                                self.link(path, scope);
                            }
                        } else {
                            self.link(text, scope);
                        }
                        self.possible(text, scope);
                    }
                    _ => self.possible(text, scope),
                }
            }
        } else if let Some(text) = value.as_str() {
            self.possible(text, scope);
        }
    }

    fn markdown(&mut self, text: &str, scope: &Scope) {
        if !text.contains('/') && !text.contains('%') {
            return;
        }
        for event in Parser::new(text) {
            match event {
                Event::Start(Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. }) => {
                    self.link(&dest_url, scope)
                }
                Event::Html(html) | Event::InlineHtml(html) => self.markup(&html, scope),
                Event::Text(s) | Event::Code(s) => self.possible(&s, scope),
                _ => (),
            }
        }
    }

    fn notes(&mut self, db: &Connection, book: i64, ws: Option<i64>, live: bool) -> Result<()> {
        let mut query = db.prepare(
            "WITH docs AS (SELECT n.id,n.source_path,b.source_path AS box,n.trash
             FROM notes n JOIN books b ON b.id=n.book WHERE b.workspace=?1 OR b.id=?2)
             SELECT d.id,d.source_path,d.box,n.structure,n.body,
             CASE WHEN d.trash THEN '回收站' ELSE '笔记' END
             FROM docs d JOIN notes n ON n.id=d.id WHERE NOT ?3 OR NOT d.trash
             UNION ALL SELECT d.id,d.source_path,d.box,h.structure,h.body,'历史版本'
             FROM docs d JOIN history h ON h.note=d.id WHERE NOT ?3
             UNION ALL SELECT d.id,d.source_path,d.box,n.source,'','导入原文'
             FROM docs d JOIN notes n ON n.id=d.id WHERE NOT ?3 AND n.source IS NOT NULL AND n.source IS NOT n.structure"
        )?;
        let mut rows = query.query(params![ws, book, live])?;
        while let Some(r) = rows.next()? {
            let doc: Option<String> = r.get(1)?;
            let raw: Option<String> = r.get(3)?;
            let folder: Option<String> = r.get(2)?;
            let reason: String = r.get(5)?;
            let scope = Scope {
                note: Some(r.get(0)?),
                document: doc.as_deref().and_then(|s| s.strip_suffix(".sy")),
                book: folder.as_deref(),
                reason: &reason,
                block: None,
            };
            if let Some(raw) = raw {
                if let Ok(tree) = serde_json::from_str(raw.trim_start_matches('\u{feff}')) {
                    self.node(&tree, &scope, false);
                    // The title stores its own serialized inline tree. Only
                    // enter this separate JSON layer once at the root.
                    if tree.get("DocumentTitle").is_some() {
                        match crate::rich_title::read(&tree) {
                            Ok(Some(title)) => self.node(
                                &Value::Array(title.nodes),
                                &Scope {
                                    block: tree["ID"].as_str(),
                                    ..scope
                                },
                                false,
                            ),
                            _ => self.incomplete = Some("存在无法读取的富标题"),
                        }
                    }
                } else {
                    self.incomplete = Some("存在无法读取的笔记");
                }
            } else {
                self.markdown(
                    r.get_ref(4)?
                        .as_str()
                        .map_err(|_| Error::Invalid("无法读取笔记正文"))?,
                    &scope,
                );
            }
        }
        Ok(())
    }

    // Only primary items supply missing AV locations. For cleanup the full
    // persisted object, original and edited, is still scanned separately.
    fn active_view(&mut self, obj: &Value) {
        let Some(id) = obj["id"].as_str() else { return };
        let Some(locations) = self.views.get(id).cloned() else {
            return;
        };
        let Some(fields) = obj["keyValues"].as_array() else {
            return;
        };
        let Some(primary) = fields
            .iter()
            .find(|v| v["key"]["type"] == "block")
            .and_then(|f| f["values"].as_array())
        else {
            return;
        };
        self.resolved.insert(id.to_owned());
        let active: BTreeSet<_> = primary
            .iter()
            .filter(|v| v["block"].is_object())
            .filter_map(|v| v["blockID"].as_str())
            .filter(|id| !id.is_empty())
            .collect();
        // Visit once and fan out the missing paths, independent of the
        // number of documents embedding this database.
        let Some((note, block)) = locations.first() else {
            return;
        };
        let scope = Scope {
            note: Some(*note),
            block: Some(block),
            reason: "笔记",
            book: None,
            document: None,
        };
        let previous = std::mem::take(&mut self.missing);
        for v in fields
            .iter()
            .filter_map(|f| f["values"].as_array())
            .flatten()
        {
            if v["blockID"]
                .as_str()
                .is_some_and(|key| active.contains(key))
            {
                self.node(v, &scope, false);
            }
        }
        let missing = std::mem::replace(&mut self.missing, previous);
        if missing.len().saturating_mul(locations.len()) > 50_000 {
            self.incomplete = Some("数据库缺失附件位置过多");
            return;
        }
        for dest in missing {
            for (note, block) in &locations {
                self.missing_link(&dest.path, *note, Some(block));
            }
        }
    }

    fn extras(&mut self, db: &Connection, ws: i64, live: bool) -> Result<()> {
        let mut q = db.prepare(
            "SELECT path,
             CASE WHEN length(data)<=33554432 THEN data END,
             CASE WHEN length(edited)<=33554432 THEN edited END,
             length(data)>33554432 OR coalesce(length(edited)>33554432,0)
             FROM current_resources WHERE workspace=? AND
            (instr('/'||path,'/storage/av/')>0 OR path LIKE 'templates/%.md'
             OR instr('/'||path,'/.siyuan/')>0)",
        )?;
        let mut view_files = BTreeMap::<String, usize>::new();
        let mut paths=db.prepare("SELECT path FROM current_resources WHERE workspace=? AND instr('/'||path,'/storage/av/')>0")?;
        for path in paths.query_map([ws], |r| r.get::<_, String>(0))? {
            if let Some(id) = path?
                .rsplit('/')
                .next()
                .and_then(|name| name.strip_suffix(".json"))
            {
                *view_files.entry(id.to_owned()).or_default() += 1;
            }
        }
        let mut rows = q.query([ws])?;
        while let Some(r) = rows.next()? {
            let path: String = r.get(0)?;
            // Workspace ignore rules are not notebook JSON or an asset reference.
            if path == crate::workspace::ASSET_RULES {
                continue;
            }
            if r.get::<_, bool>(3)? {
                self.incomplete = Some("存在超过 32 MiB 的配置、模板或数据库视图");
            }
            let template = path.starts_with("templates/");
            let reason = if template {
                "模板"
            } else if path.contains("storage/av/") {
                "数据库视图"
            } else {
                "笔记本配置"
            };
            let scope = Scope {
                note: None,
                book: None,
                document: None,
                reason,
                block: None,
            };
            let mut latest = true;
            for col in [2, 1] {
                let Some(bytes) = r
                    .get_ref(col)?
                    .as_blob_or_null()
                    .map_err(|_| Error::Invalid("无法读取引用数据"))?
                else {
                    continue;
                };
                let Ok(text) = std::str::from_utf8(bytes) else {
                    self.incomplete = Some("部分资源引用数据无法解码");
                    continue;
                };
                if template {
                    self.markdown(text, &scope);
                } else if let Ok(obj) = serde_json::from_str(text.trim_start_matches('\u{feff}')) {
                    let json = text.trim_start_matches('\u{feff}');
                    if crate::unique_json::check(json).is_err() {
                        self.incomplete = Some("视图或配置含有歧义键");
                    }
                    self.node(&obj, &scope, false);
                    if latest
                        && reason == "数据库视图"
                        && let Some(id) = obj["id"].as_str()
                        && path
                            .rsplit('/')
                            .next()
                            .and_then(|name| name.strip_suffix(".json"))
                            == Some(id)
                        && view_files.get(id) == Some(&1)
                    {
                        self.active_view(&obj);
                    }
                    latest = false;
                } else {
                    self.incomplete = Some("部分数据库视图或配置无法解析");
                }
            }
        }
        if self.views.keys().any(|id| !self.resolved.contains(id)) {
            self.incomplete = Some("存在缺失、重名或无法定位的数据库视图");
        }
        if !live && db.table_exists(None, "native_history")? {
            let mut q = db.prepare("SELECT h.raw FROM native_history h JOIN books b ON b.id=h.book WHERE b.workspace=?")?;
            let mut rows = q.query([ws])?;
            let scope = Scope {
                note: None,
                book: None,
                document: None,
                reason: "思源文件历史",
                block: None,
            };
            while let Some(r) = rows.next()? {
                let raw: String = r.get(0)?;
                let Ok(tree) = serde_json::from_str::<Value>(raw.trim_start_matches('\u{feff}'))
                else {
                    self.incomplete = Some("存在无法读取的思源历史");
                    continue;
                };
                self.node(&tree, &scope, false);
                if tree.get("DocumentTitle").is_some() {
                    match crate::rich_title::read(&tree) {
                        Ok(Some(title)) => self.node(&Value::Array(title.nodes), &scope, false),
                        _ => self.incomplete = Some("存在无法读取的历史富标题"),
                    }
                }
            }
        }
        Ok(())
    }
}

impl Store {
    pub fn asset_usage(&self, book: i64) -> Result<Vec<AssetUsage>> {
        Ok(self.asset_report(book)?.files)
    }
    pub fn asset_report(&self, book: i64) -> Result<AssetReport> {
        let tx = self.0.unchecked_transaction()?;
        inspect(&tx, book)
    }
}
pub(crate) fn inspect(tx: &Connection, book: i64) -> Result<AssetReport> {
    let ws: Option<i64> = tx.query_row("SELECT workspace FROM books WHERE id=?", [book], |r| {
        r.get(0)
    })?;
    // Do not label an asset unused because another book was hidden.
    if tx.prepare("SELECT 1 FROM main.books b JOIN book_flags f ON b.id=f.book WHERE b.workspace=? AND (closed OR trashed)")?.exists([ws])?{
            return Err(Error::Invalid("统计引用需要完整的工作空间，请先还原并打开全部笔记本"));
        }
    let mut scan = Scan::default();
    let mut q = tx.prepare(
            "SELECT id,path,length(data),NULL FROM current_resources WHERE workspace=?1 AND instr('/'||path,'/assets/')>0
            UNION ALL SELECT -a.id,a.path,length(a.data),a.note FROM attachments a JOIN notes n ON n.id=a.note
            JOIN books b ON b.id=n.book WHERE b.workspace=?1 OR b.id=?2 ORDER BY path")?;
    let mut rows = q.query(params![ws, book])?;
    while let Some(r) = rows.next()? {
        scan.add(r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?);
    }
    scan.notes(tx, book, ws, false)?;
    if let Some(ws) = ws {
        scan.extras(tx, ws, false)?;
        let complete: bool = tx.table_exists(None, "workspace_origins")?
            && tx.query_row(
                "SELECT coalesce((SELECT full_import FROM workspace_origins WHERE workspace=?),0)",
                [ws],
                |r| r.get(0),
            )?;
        if !complete {
            scan.incomplete = Some("仅导入部分工作空间");
        }
    }
    for file in &mut scan.files {
        if file.status != "unused" {
            continue;
        }
        let reason = if file.path.ends_with(".sya") {
            Some("PDF 批注伴随文件")
        } else if file.path.ends_with("ocr-texts.json")
            || file.path.ends_with("android-notification-texts.txt")
        {
            Some("系统资源")
        } else {
            scan.incomplete
        };
        if let Some(reason) = reason {
            file.status = "uncertain";
            file.reason = reason.to_owned();
        }
    }
    if let Some(ws) = ws {
        super::cleanup::classify(tx, book, ws, &mut scan.files)?;
    } else {
        for file in &mut scan.files {
            if file.status == "unused" {
                file.reason.push_str("；本地附加文件仅供检查");
            }
        }
    }
    let previous = retained(tx, book, ws)?;
    for file in &mut scan.files {
        if previous.contains(&file.id) && file.status != "archived" {
            file.status = "retained";
            file.reason = "改名或复用前的文件，供历史和回收站恢复使用".into();
            file.token = None;
        }
    }
    Ok(AssetReport {
        files: scan.files,
        missing: scan.missing.into_iter().collect(),
        incomplete: scan.incomplete,
    })
}

// Retire only names proven unused by the current documents. Recomputing at
// export also covers history restoration, sync and edits from another window.
pub(crate) fn retained(db: &Connection, book: i64, ws: Option<i64>) -> Result<BTreeSet<i64>> {
    let mut q = db.prepare(
        "SELECT id,path,length(data),NULL FROM current_resources
        WHERE workspace=?1 AND id IN (SELECT old FROM asset_promotions)
        UNION ALL SELECT -a.id,a.path,length(a.data),a.note FROM attachments a
        JOIN notes n ON n.id=a.note JOIN books b ON n.book=b.id
        WHERE (b.workspace=?1 OR b.id=?2) AND -a.id IN (SELECT old FROM asset_promotions)",
    )?;
    let mut rows = q.query(params![ws, book])?;
    let mut scan = Scan::default();
    while let Some(r) = rows.next()? {
        scan.add(r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?);
    }
    if scan.files.is_empty() || db.prepare("SELECT 1 FROM main.books b JOIN book_flags f ON b.id=f.book WHERE b.workspace=? AND (closed OR trashed)")?.exists([ws])? {
        return Ok(BTreeSet::new());
    }
    scan.notes(db, book, ws, true)?;
    if let Some(ws) = ws {
        scan.extras(db, ws, true)?;
    }
    if scan.incomplete.is_some() {
        return Ok(BTreeSet::new());
    }
    let protected = if let Some(ws) = ws {
        super::cleanup::optional_assets(db, ws, false)?
    } else {
        BTreeSet::new()
    };
    Ok(scan
        .files
        .into_iter()
        .filter(|a| a.status == "unused" && !protected.contains(&a.id))
        .map(|a| a.id)
        .collect())
}

pub(super) fn check_extras(db: &Connection, ws: i64, path: &str) -> Result<()> {
    let mut scan = Scan::default();
    scan.add(1, path.to_owned(), 0, None);
    scan.extras(db, ws, true)?;
    if scan.incomplete.is_some() || scan.files[0].status != "unused" {
        return Err(Error::Invalid(
            "数据库、模板或配置存在相关引用或无法完整检查，未改动附件",
        ));
    }
    Ok(())
}

// Final independent audit: the existing inventory also recognizes normalized
// paths, encoded HTML, whole directories and Markdown in rich table cells.
pub(super) fn remaining(tree: &Value, url: &str) -> bool {
    let mut scan = Scan::default();
    scan.add(1, url.to_owned(), 0, None);
    let scope = Scope {
        note: None,
        book: None,
        document: None,
        block: None,
        reason: "引用检查",
    };
    scan.node(tree, &scope, false);
    if tree.get("DocumentTitle").is_some() {
        match crate::rich_title::read(tree) {
            Ok(Some(title)) => scan.node(&Value::Array(title.nodes), &scope, false),
            _ => return true,
        }
    }
    scan.incomplete.is_some() || scan.files[0].status != "unused"
}
