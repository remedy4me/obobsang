use super::{
    scan::{Source, markdown},
    *,
};
use crate::{Draft, Store, md_import, siyuan};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use sha2_10::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::Path,
};

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Destination {
    pub book: i64,
    pub parent: Option<i64>,
    pub wrap: bool,
}
struct Doc {
    parent: Option<usize>,
    key: String,
    original: Draft,
    root: Value,
    copies: BTreeMap<String, (usize, String)>,
}
struct Import {
    plan: Manifest,
    docs: Vec<Doc>,
    source: Source,
}
#[derive(Default)]
struct Addresses {
    roots: BTreeMap<String, String>,
    names: HashMap<String, Option<String>>,
    sections: HashMap<(String, String), Option<String>>,
    assets: HashMap<String, Option<String>>,
    ids: HashSet<String>,
}
fn put<K: std::hash::Hash + Eq>(map: &mut HashMap<K, Option<String>>, key: K, target: &str) {
    let slot = map.entry(key).or_insert_with(|| Some(target.into()));
    if slot.as_deref() != Some(target) {
        *slot = None
    }
}
impl Addresses {
    fn collect(&mut self, key: &str, n: &mut Value) -> Result<()> {
        if let Some(id) = n["ID"].as_str() {
            if !self.ids.insert(id.into()) {
                return Err(DUP);
            }
            if self.ids.len() > 100000 {
                return Err(LARGE);
            }
            if n["Type"] == "NodeHeading" {
                let id = id.to_owned();
                // SiYuan's standard Markdown export uses this inert span to
                // keep links to headings stable across changes to their text.
                if let Some(nodes) = n["Children"].as_array_mut()
                    && let Some(i) = nodes.iter().position(|c| c["Type"] == "NodeText")
                    && let Some(anchor) = nodes[i]["Data"]
                        .as_str()
                        .and_then(|s| s.strip_prefix(r#"<span id=""#))
                        .and_then(|s| s.strip_suffix(r#"" style="display: none;">"#))
                        .filter(|id| crate::api::valid(id))
                    && nodes
                        .get(i + 1)
                        .is_some_and(|c| c["Type"] == "NodeText" && c["Data"] == "</span>")
                {
                    put(&mut self.sections, (key.into(), anchor.to_owned()), &id);
                    nodes.drain(i..i + 2);
                }
                let text = caption(n);
                let heading = text.trim().to_lowercase();
                for name in [
                    heading.clone(),
                    heading.split_whitespace().collect::<Vec<_>>().join("-"),
                ] {
                    put(&mut self.sections, (key.into(), name), &id);
                }
            }
        }
        if let Some(nodes) = n["Children"].as_array_mut() {
            for c in nodes {
                self.collect(key, c)?;
            }
        }
        Ok(())
    }
    fn resolve(
        &self,
        folder: &str,
        raw: &str,
        current: &str,
        image: bool,
        source: &Source,
    ) -> Result<Target> {
        if raw.len() > 4096 || raw.chars().any(char::is_control) {
            return Err(PATH);
        }
        let wiki = raw.starts_with("md-wiki:");
        let raw = raw.strip_prefix("md-wiki:").unwrap_or(raw);
        if remote(raw) {
            return Ok(if image || wiki {
                Target::Skip
            } else {
                Target::Web
            });
        }
        if raw.starts_with('/') || raw.starts_with("file:") || raw.contains('\\') {
            return Err(PATH);
        }
        if raw
            .split(['?', '#'])
            .next()
            .is_some_and(|p| p.contains(':'))
        {
            return Ok(Target::Skip);
        }
        let end = raw.find(['?', '#']).unwrap_or(raw.len());
        let (url, suffix) = raw.split_at(end);
        let name = crate::assets::unescape(url);
        if name.starts_with('/')
            || name.contains(['%', ':', '\\', '\0'])
            || name.split('/').count() != url.split('/').count()
        {
            return Err(PATH);
        }
        let mut stack = folder
            .split('/')
            .filter(|c| !c.is_empty())
            .collect::<Vec<_>>();
        for part in name.split('/') {
            match part {
                "." | "" => continue,
                ".." => {
                    stack.pop().ok_or(PATH)?;
                }
                _ if part.starts_with('.') => return Err(PATH),
                _ => stack.push(part),
            }
        }
        let path = stack.join("/");
        if !image && (name.is_empty() || wiki || markdown(&path)) {
            let key = |s: &str| {
                if markdown(s) {
                    s.rsplit_once('.').unwrap().0.to_owned()
                } else {
                    s.to_owned()
                }
            };
            let relative = key(&path);
            let direct = key(&name);
            let found = if name.is_empty() {
                Some(current)
            } else if self.roots.contains_key(&relative) {
                Some(relative.as_str())
            } else if wiki && self.roots.contains_key(&direct) {
                Some(direct.as_str())
            } else if wiki {
                self.names.get(&direct).and_then(Option::as_deref)
            } else {
                None
            };
            if let Some(k) = found {
                let id = if let Some(section) = suffix.strip_prefix('#').filter(|s| !s.is_empty()) {
                    self.sections
                        .get(&(
                            k.into(),
                            crate::assets::unescape(section).trim().to_lowercase(),
                        ))
                        .and_then(Option::as_ref)
                } else if suffix.is_empty() || suffix == "#" {
                    self.roots.get(k)
                } else {
                    None
                };
                return Ok(id.map_or(Target::Skip, |id| Target::Block(id.clone())));
            }
        }
        let path = if source.files.contains_key(&path) {
            path
        } else if wiki && source.files.contains_key(&name) {
            name
        } else if wiki && let Some(Some(v)) = self.assets.get(&name) {
            v.clone()
        } else {
            return Ok(Target::Skip);
        };
        if super::suffix(&path).is_none()
            || suffix.contains('?')
                && crate::assets::unescape(suffix)
                    .to_lowercase()
                    .contains("box=")
        {
            return Ok(Target::Skip);
        }
        let size = source.files[&path].bytes;
        if size == 0 || size > FILE {
            return Ok(Target::Skip);
        }
        Ok(Target::File(path, suffix.into()))
    }
}
enum Target {
    File(String, String),
    Block(String),
    Web,
    Skip,
}
fn front_matter(raw: &str, fallback: &str) -> (String, String) {
    let normalized = raw.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    let Some((meta, rest)) = normalized
        .strip_prefix("---\n")
        .and_then(|s| s.split_once("\n---"))
        .filter(|(m, r)| {
            m.len() <= 65536 && !m.contains("```") && (r.is_empty() || r.starts_with('\n'))
        })
    else {
        return (fallback.into(), raw.into());
    };
    let mut title = fallback.to_owned();
    let mut valid = false;
    for line in meta.lines() {
        if let Some((key, value)) = line.split_once(':') {
            valid = true;
            if key == "title" {
                let value = value.trim();
                let trimmed = value
                    .strip_prefix('"')
                    .and_then(|s| s.strip_suffix('"'))
                    .or_else(|| value.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')))
                    .unwrap_or(value);
                if !trimmed.trim().is_empty() && !matches!(trimmed, "|" | ">") {
                    title = trimmed.trim().into()
                }
            }
        }
    }
    if !valid {
        return (fallback.into(), raw.into());
    }
    (title, format!("```yaml\n---\n{meta}\n---\n```\n{rest}"))
}
struct Rewriter<'a> {
    db: &'a Connection,
    plan: &'a mut Manifest,
    source: &'a Source,
    addresses: &'a Addresses,
    selected: Option<&'a BTreeSet<usize>>,
    page: usize,
    key: &'a str,
    copies: &'a mut BTreeMap<String, (usize, String)>,
}
impl Rewriter<'_> {
    fn walk(&mut self, n: &mut Value) -> Result<()> {
        // A directory is not entitled to bind its arbitrary IDs to notes
        // already stored on this device.
        if n.get("TextMarkBlockRefID").is_some() {
            inert(n);
            self.plan.omitted += 1;
            return Ok(());
        }
        if let Some(href) = destination(n) {
            let folder = self.key.rsplit_once('/').map_or("", |p| p.0);
            match self.addresses.resolve(
                folder,
                href,
                self.key,
                n["Type"] == "NodeImage",
                self.source,
            )? {
                Target::File(path, tail) => {
                    if !self.copies.contains_key(&path) {
                        let index = self.plan.add(
                            path.clone(),
                            self.page,
                            self.source.files[&path].bytes,
                        )?;
                        let id = crate::notebook::fresh_folder(self.db)?;
                        let dest = format!("assets/file-{id}.{}", suffix(&path).ok_or(PATH)?);
                        self.copies.insert(path.clone(), (index, dest));
                    }
                    let (index, dest) = &self.copies[&path];
                    if self.selected.is_none_or(|s| s.contains(index)) {
                        set_destination(n, &format!("{dest}{tail}"));
                    } else {
                        inert(n);
                    }
                }
                Target::Block(id) => {
                    let obj = n.as_object_mut().ok_or(PATH)?;
                    obj.remove("TextMarkAHref");
                    obj.remove("TextMarkATitle");
                    let kind = obj["TextMarkType"]
                        .as_str()
                        .ok_or(PATH)?
                        .split_whitespace()
                        .map(|s| if s == "a" { "block-ref" } else { s })
                        .collect::<Vec<_>>()
                        .join(" ");
                    n["TextMarkType"] = json!(kind);
                    n["TextMarkBlockRefID"] = json!(id);
                    n["TextMarkBlockRefSubtype"] = json!("s");
                    self.plan.links += 1;
                }
                Target::Skip => {
                    inert(n);
                    self.plan.omitted += 1;
                }
                Target::Web => {}
            }
        } else if let Some(children) = n["Children"].as_array_mut() {
            for c in children {
                self.walk(c)?;
            }
        }
        Ok(())
    }
}
fn scope(db: &Connection, to: &Destination, hash: &mut Sha256) -> Result<usize> {
    let version:i64=db.query_row("SELECT coalesce(f.version,0) FROM books b LEFT JOIN book_flags f ON f.book=b.id WHERE b.id=?",[to.book],|r|r.get(0)).optional()?.ok_or(STALE)?;
    hash.update(format!("md-folder-v1/{to:?}/{version}"));
    let mut cur = to.parent;
    let mut depth = 0;
    while let Some(id) = cur {
        let (parent, rev): (Option<i64>, i64) = db
            .query_row(
                "SELECT parent,revision FROM notes WHERE book=? AND id=? AND trash=0",
                params![to.book, id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?
            .ok_or(STALE)?;
        hash.update(format!("/{id}/{rev}"));
        depth += 1;
        if depth > 128 {
            return Err(LARGE);
        }
        cur = parent;
    }
    Ok(depth)
}
impl Store {
    fn folder_plan(
        &self,
        path: &Path,
        to: &Destination,
        selected: Option<&BTreeSet<usize>>,
    ) -> Result<Import> {
        let db = &self.0;
        let mut hash = Sha256::new();
        let depth = scope(db, to, &mut hash)?;
        let source = Source::new(path)?;
        hash.update(format!("{path:?}"));
        let mut paths = BTreeMap::<String, Option<String>>::new();
        let mut addresses = Addresses::default();
        for file in source.files.keys() {
            if !markdown(file) {
                put(
                    &mut addresses.assets,
                    file.rsplit('/').next().unwrap().to_owned(),
                    file,
                );
                continue;
            }
            let stem = file.rsplit_once('.').unwrap().0;
            if paths
                .insert(stem.to_owned(), Some(file.clone()))
                .is_some_and(|p| p.is_some())
            {
                return Err(DUP);
            }
            for (pos, _) in file.match_indices('/') {
                paths.entry(file[..pos].to_owned()).or_default();
            }
            if paths.len() > 500 {
                return Err(LARGE);
            }
        }
        if paths.is_empty() {
            return Err(Error::Invalid("所选目录没有 .md 或 .markdown 文档"));
        }
        if to.wrap {
            paths.insert(String::new(), None);
        }
        let mut plan = Manifest::default();
        let mut docs = Vec::new();
        let mut indices = BTreeMap::new();
        let mut titles = HashSet::new();
        let mut siblings =
            db.prepare("SELECT title FROM notes WHERE book=? AND parent IS ? AND trash=0")?;
        for title in siblings.query_map((to.book, to.parent), |r| r.get::<_, String>(0))? {
            titles.insert((None, title?.to_lowercase()));
        }
        let mut total = 0;
        let mut expanded = 0;
        for (key, file) in paths {
            let page = docs.len();
            let level = key.matches('/').count() + usize::from(to.wrap && !key.is_empty());
            if page >= 500 || level + depth >= 128 || level > 32 {
                return Err(LARGE);
            }
            let parent = if let Some((folder, _)) = key.rsplit_once('/') {
                Some(*indices.get(folder).ok_or(PATH)?)
            } else if to.wrap && !key.is_empty() {
                Some(0)
            } else {
                None
            };
            let basename = if key.is_empty() {
                &source.name
            } else {
                key.rsplit('/').next().unwrap()
            };
            let content = if let Some(file) = &file {
                total += source.files[file].bytes;
                if total > 32 << 20 {
                    return Err(LARGE);
                }
                String::from_utf8(source.read(file, 8 << 20)?)
                    .map_err(|_| Error::Invalid("请使用 UTF-8 编码的 Markdown 文件"))?
            } else {
                String::new()
            };
            let (title, body) = front_matter(&content, basename);
            if title.trim().is_empty()
                || title.chars().any(char::is_control)
                || !titles.insert((parent, title.to_lowercase()))
            {
                return Err(DUP);
            }
            hash.update(format!("/{key:?}/{file:?}/{title:?}"));
            hash.update(Sha256::digest(content.as_bytes()));
            let original = Draft {
                title: title.clone(),
                body: content,
            };
            crate::check(&original)?;
            let mut root = md_import::tree(db, &title, &body, true)?;
            expanded += root.to_string().len();
            if expanded > 64 << 20 {
                return Err(LARGE);
            }
            addresses
                .roots
                .insert(key.clone(), root["ID"].as_str().ok_or(PATH)?.to_string());
            addresses.collect(&key, &mut root)?;
            put(&mut addresses.names, basename.to_owned(), &key);
            put(&mut addresses.names, title.clone(), &key);
            indices.insert(key.clone(), page);
            plan.pages.push(Page {
                title,
                path: file.clone().unwrap_or_else(|| format!("{key}/")),
                depth: level,
                synthetic: file.is_none(),
            });
            docs.push(Doc {
                parent,
                key,
                original,
                root,
                copies: Default::default(),
            });
        }
        for (page, doc) in docs.iter_mut().enumerate() {
            Rewriter {
                db,
                plan: &mut plan,
                source: &source,
                addresses: &addresses,
                selected,
                page,
                key: &doc.key,
                copies: &mut doc.copies,
            }
            .walk(&mut doc.root)?;
        }
        for f in &plan.files {
            hash.update(format!(
                "{}/{:?}/{:?}",
                f.page, f.path, source.files[&f.path]
            ));
        }
        plan.token = format!("{:x}", hash.finalize());
        Ok(Import { plan, docs, source })
    }
    pub fn preview_md_folder(&self, path: &Path, to: &Destination) -> Result<Manifest> {
        let _tx = self.0.unchecked_transaction()?;
        Ok(self.folder_plan(path, to, None)?.plan)
    }
    pub fn import_md_folder(
        &self,
        path: &Path,
        to: &Destination,
        choice: &Selection,
    ) -> Result<Vec<i64>> {
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        let wanted = choice.files.iter().copied().collect();
        let Import { plan, docs, source } = self.folder_plan(path, to, Some(&wanted))?;
        let selected = plan.selected(choice)?;
        let mut ids = Vec::new();
        for (i, doc) in docs.into_iter().enumerate() {
            let parent = doc.parent.map(|k| ids[k]).or(to.parent);
            let raw = doc.root.to_string();
            let (_, draft) = siyuan::parse(&raw)?;
            let id = self.create(to.book, doc.original)?;
            tx.execute(
                "UPDATE main.notes SET parent=?,position=? WHERE id=?",
                params![parent, i, id],
            )?;
            for (file, (index, dest)) in doc.copies {
                if !selected.contains(&index) {
                    continue;
                }
                let data = source.read(&file, FILE)?;
                tx.execute(
                    "INSERT INTO attachments(note,path,data) VALUES(?,?,?)",
                    params![id, dest, data],
                )?;
            }
            self.write_revision(id, 1, draft, Some(raw))?;
            ids.push(id);
        }
        tx.commit()?;
        Ok(ids)
    }
}
