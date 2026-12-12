//! Structural checks beyond DejaVu's path-level comparison. Only inspect
//! bounded JSON values. A path in a document is never opened on the host.
use super::{Change, LIMIT, Side, Version};
use crate::{Result, api::valid, repository::Entry, unique_json};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeSet, HashMap};
use zeroize::Zeroizing;

/// Live document hierarchy only. A copy in trash/history is a separate file.
pub(in crate::repository) fn document(path: &str) -> Option<&str> {
    let (dir, name) = path
        .strip_prefix('/')?
        .strip_suffix(".sy")?
        .rsplit_once('/')?;
    (valid(name) && dir.split('/').all(valid)).then_some(name)
}

#[derive(Default, Debug)]
pub(super) struct Links {
    blocks: Vec<String>,
    references: Vec<String>,
    assets: Vec<String>,
    views: Vec<String>,
    pub normalized: Option<[u8; 32]>,
    pub folded: bool,
}

#[derive(Default)]
pub(super) struct Scanner {
    bytes: u64,
    links: usize,
    pub unscanned: usize,
}

fn asset(raw: &str) -> Option<String> {
    let raw = raw.trim_start_matches("./").trim_start_matches('/');
    let raw = raw.split(['?', '#']).next()?;
    if raw.len() > 4096 || !raw.starts_with("assets/") {
        return None;
    }
    let mut value = raw.to_owned();
    if raw.contains('%') {
        let encoded = raw.replace('+', "%2B").replace('&', "%26");
        value = url::form_urlencoded::parse(format!("p={encoded}").as_bytes())
            .next()?
            .1
            .to_string();
    }
    if value.split('/').any(|s| matches!(s, "" | "." | "..")) || value.contains('\\') {
        return None;
    }
    Some(value)
}

impl Scanner {
    pub fn scan(
        &mut self,
        entry: &Entry,
        read: impl FnOnce() -> Result<Zeroizing<Vec<u8>>>,
    ) -> Result<Links> {
        let mut links = Links::default();
        let doc = entry.path.ends_with(".sy");
        if !doc && !(entry.path.ends_with(".json") && entry.path.contains("/storage/av/")) {
            return Ok(links);
        }
        if entry.size > (4 << 20) || self.bytes + entry.size > (128 << 20) {
            self.unscanned += 1;
            return Ok(links);
        }
        self.bytes += entry.size;
        let raw = read()?;
        let bytes = raw.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&raw);
        let parsed = std::str::from_utf8(bytes)
            .ok()
            .filter(|s| unique_json::check(s).is_ok())
            .and_then(|s| serde_json::from_str::<Value>(s).ok());
        let Some(mut tree) = parsed.filter(Value::is_object) else {
            self.unscanned += 1;
            return Ok(links);
        };
        self.walk(&mut tree, &mut links, doc)?;
        if doc && tree.get("Type").and_then(Value::as_str) == Some("NodeDocument") {
            links.normalized =
                Some(Sha256::digest(Zeroizing::new(super::super::json(&tree)?)).into());
        }
        Ok(links)
    }

    fn walk(&mut self, data: &mut Value, links: &mut Links, doc: bool) -> Result<()> {
        match data {
            Value::Array(items) => {
                for item in items {
                    self.walk(item, links, doc)?;
                }
            }
            Value::Object(items) => {
                if doc
                    && items.contains_key("Type")
                    && items.get("ID").and_then(Value::as_str).is_some_and(valid)
                    && let Some(attrs) = items.get_mut("Properties").and_then(Value::as_object_mut)
                {
                    links.folded |= attrs.remove("fold").is_some();
                    links.folded |= attrs.remove("heading-fold").is_some();
                    attrs.remove("updated");
                }
                for (name, item) in items {
                    if let Some(value) = item.as_str() {
                        let pair = match name.as_str() {
                            "ID" if doc && valid(value) => {
                                Some((&mut links.blocks, value.to_owned()))
                            }
                            "AttributeViewID" | "avID" if valid(value) => {
                                Some((&mut links.views, value.to_owned()))
                            }
                            "TextMarkBlockRefID" | "NodeBlockRefID" | "blockID" if valid(value) => {
                                Some((&mut links.references, value.to_owned()))
                            }
                            _ => asset(value).map(|path| (&mut links.assets, path)),
                        };
                        if let Some((out, value)) = pair {
                            self.links += 1;
                            if self.links > 500_000 {
                                return Err(LIMIT);
                            }
                            out.push(value);
                        }
                    } else {
                        self.walk(item, links, doc)?;
                    }
                }
            }
            _ => (),
        }
        Ok(())
    }
}

fn selected(change: &Change, side: Side) -> Option<&Version> {
    match side {
        Side::Local => change.local.as_ref(),
        Side::Cloud => change.cloud.as_ref(),
    }
}

#[derive(Default)]
struct Scope<'a> {
    paths: HashMap<&'a str, usize>,
    lowercase: HashMap<String, usize>,
    blocks: HashMap<&'a str, usize>,
}

impl<'a> Scope<'a> {
    fn collect(changes: &'a [Change], unchanged: &'a [Version], side: Side) -> Self {
        let mut map = Self::default();
        // Stable paths still participate in scoped asset lookup.
        for file in unchanged {
            map.paths.insert(&file.path, usize::MAX);
        }
        for (i, item) in changes.iter().enumerate() {
            if let Some(file) = selected(item, side) {
                map.paths.insert(file.path.as_str(), i);
                map.lowercase.insert(file.path.to_lowercase(), i);
                if document(&file.path).is_some() {
                    for id in &file.links.blocks {
                        map.blocks.insert(id, i);
                    }
                }
            }
        }
        map
    }
}

pub(super) struct Edges(pub BTreeSet<(usize, usize)>);

impl Edges {
    fn prohibit(&mut self, side: Side, owner: usize, target: usize) -> Result<()> {
        if owner != target {
            self.0.insert(if side == Side::Local {
                (owner, target)
            } else {
                (target, owner)
            });
            if self.0.len() > 100_000 {
                return Err(LIMIT);
            }
        }
        Ok(())
    }

    fn inspect(
        &mut self,
        changes: &[Change],
        side: Side,
        here: &Scope<'_>,
        other: &Scope<'_>,
    ) -> Result<()> {
        for (i, item) in changes.iter().enumerate() {
            let Some(file) = selected(item, side) else {
                continue;
            };
            let lower = file.path.to_lowercase();
            if let Some(&j) = other.lowercase.get(&lower) {
                self.prohibit(side, i, j)?;
            }
            for (end, _) in lower.match_indices('/').skip(1) {
                if let Some(&j) = other.lowercase.get(&lower[..end]) {
                    self.prohibit(side, i, j)?;
                }
            }
            if document(&file.path).is_some() {
                for id in &file.links.blocks {
                    if let Some(&j) = other.blocks.get(id.as_str()) {
                        self.prohibit(side, i, j)?;
                    }
                }
            }
            // A reference to a known block may follow its document to a new
            // location. Protect it specifically when the block disappears.
            for id in &file.links.references {
                if let Some(&j) = here.blocks.get(id.as_str())
                    && other.blocks.get(id.as_str()) != Some(&j)
                {
                    self.prohibit(side, i, j)?;
                }
            }
            let mut require = |candidates: &[String]| -> Result<()> {
                let Some(position) = candidates
                    .iter()
                    .position(|p| here.paths.contains_key(p.as_str()))
                else {
                    return Ok(());
                };
                let path = candidates[position].as_str();
                let j = here.paths[path];
                if j != usize::MAX && other.paths.get(path) != Some(&j) {
                    self.prohibit(side, i, j)?;
                }
                // A new private copy can silently shadow the workspace asset.
                for prior in &candidates[..position] {
                    if let Some(&j) = other.paths.get(prior.as_str())
                        && j != usize::MAX
                    {
                        self.prohibit(side, i, j)?;
                    }
                }
                Ok(())
            };
            let parent = file.path.rsplit_once('/').map_or("", |v| v.0);
            let book = file.path[1..].split('/').next().unwrap_or("");
            if document(&file.path).is_some() {
                require(&[format!("/{book}/.siyuan/conf.json")])?;
                if parent[1..].contains('/') {
                    require(&[format!("{parent}.sy")])?;
                }
            }
            if let Some((owner, _)) = file.path.split_once("/assets/")
                && !owner.is_empty()
                && owner[1..].contains('/')
            {
                require(&[format!("{owner}.sy")])?;
            }
            for av in &file.links.views {
                require(&[
                    format!("/{book}/storage/av/{av}.json"),
                    format!("/storage/av/{av}.json"),
                ])?;
            }
            for asset in &file.links.assets {
                require(&[
                    format!("{}/{asset}", file.path.trim_end_matches(".sy")),
                    format!("/{book}/{asset}"),
                    format!("/{asset}"),
                ])?;
            }
        }
        Ok(())
    }

    fn notebook_groups(&mut self, changes: &[Change]) -> Result<()> {
        // A notebook encryption transition, or a change to a notebook's
        // title document and its configuration, must not be split across
        // devices. We only couple the entries that actually differ.
        let affected = changes
            .iter()
            .enumerate()
            .filter(|(_, item)| match (&item.local, &item.cloud) {
                (Some(a), Some(b)) => a.path != b.path || a.content != b.content,
                (None, None) => false,
                _ => true,
            })
            .map(|(i, c)| (c.path.as_str(), i))
            .collect::<HashMap<_, _>>();
        for &i in affected.values() {
            let item = &changes[i];
            for file in [&item.base, &item.local, &item.cloud].into_iter().flatten() {
                let Some((book, suffix)) = file.path[1..].split_once('/') else {
                    continue;
                };
                if !valid(book) {
                    continue;
                }
                let mut tie = |name: &str| -> Result<()> {
                    if let Some(&j) = affected.get(name) {
                        self.prohibit(Side::Local, i, j)?;
                        self.prohibit(Side::Cloud, i, j)?;
                    }
                    Ok(())
                };
                tie(&format!("/{book}/.siyuan/notebook-crypto-backup.json"))?;
                if suffix == ".siyuan/notebook-crypto-backup.json" {
                    tie("/.siyuan/data-crypto-backup.json")?;
                }
                if suffix == format!("{book}.sy") || suffix == ".siyuan/boxDoc.json" {
                    tie(&format!("/{book}/.siyuan/conf.json"))?;
                    tie(&format!("/{book}/.siyuan/boxDoc.json"))?;
                }
            }
        }
        Ok(())
    }

    pub fn new(changes: &[Change], unchanged: &[Version]) -> Result<Self> {
        let local = Scope::collect(changes, unchanged, Side::Local);
        let cloud = Scope::collect(changes, unchanged, Side::Cloud);
        let mut edges = Self(BTreeSet::new());
        edges.notebook_groups(changes)?;
        edges.inspect(changes, Side::Local, &local, &cloud)?;
        edges.inspect(changes, Side::Cloud, &cloud, &local)?;
        Ok(edges)
    }
}

// One snapshot, scanned with the same scoped dependency extraction as the
// three-way merger. Do not send document bodies or reference text to the UI.
#[derive(Default)]
pub(in crate::repository) struct Audit {
    scanner: Scanner,
    paths: HashMap<String, Links>,
    blocks: std::collections::HashSet<String>,
    unresolved: BTreeSet<[u8; 32]>,
}

impl Audit {
    pub(in crate::repository) fn add(&mut self, file: &Entry, bytes: &[u8]) -> Result<()> {
        let prior = self.scanner.unscanned;
        let links = self
            .scanner
            .scan(file, || Ok(Zeroizing::new(bytes.to_vec())))?;
        if self.scanner.unscanned != prior {
            let mut id = Sha256::new();
            id.update(b"unscanned\0");
            id.update(file.path.as_bytes());
            id.update([0]);
            id.update(bytes);
            self.unresolved.insert(id.finalize().into());
        }
        if document(&file.path).is_some() {
            for id in &links.blocks {
                if !self.blocks.insert(id.clone()) {
                    return Err(crate::Error::Invalid(
                        "存在重复的文档或块 ID，已停止自动备份",
                    ));
                }
            }
        }
        self.paths.insert(file.path.clone(), links);
        Ok(())
    }

    pub(in crate::repository) fn finish(mut self) -> (usize, usize, BTreeSet<[u8; 32]>) {
        let mut refs = 0;
        for (path, links) in &self.paths {
            let book = path[1..].split('/').next().unwrap_or_default();
            let mut require = |kind: &str, target: &str, ok: bool| {
                refs += 1;
                if !ok {
                    self.unresolved.insert(
                        Sha256::digest(format!("{kind}\0{path}\0{target}").as_bytes()).into(),
                    );
                }
            };
            for id in &links.references {
                require("block", id, self.blocks.contains(id));
            }
            for view in &links.views {
                require(
                    "av",
                    view,
                    self.paths
                        .contains_key(&format!("/{book}/storage/av/{view}.json"))
                        || self.paths.contains_key(&format!("/storage/av/{view}.json")),
                );
            }
            for asset in &links.assets {
                require(
                    "asset",
                    asset,
                    self.paths
                        .contains_key(&format!("{}/{asset}", path.trim_end_matches(".sy")))
                        || self.paths.contains_key(&format!("/{book}/{asset}"))
                        || self.paths.contains_key(&format!("/{asset}")),
                );
            }
        }
        (refs, self.scanner.unscanned, self.unresolved)
    }
}
