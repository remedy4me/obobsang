use super::{LARGE, Plan};
use crate::{Error, Result, blocks, siyuan};
use regex::Regex;
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    sync::LazyLock,
};

static BLOCK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?-u:\b[0-9]{14}-[a-z0-9]{7}\b)").unwrap());
const AMBIGUOUS: Error = Error::Invalid("原文含重复或不明确的块 ID，无法安全复制");
pub(super) struct Ids<'a> {
    db: &'a Connection,
    now: &'a str,
    map: HashMap<String, String>,
    used: HashSet<String>,
    seen: HashSet<String>,
}
impl<'a> Ids<'a> {
    pub fn new(db: &'a Connection, now: &'a str, plan: &Plan) -> Result<Self> {
        let mut ids = Self {
            db,
            now,
            map: HashMap::new(),
            used: HashSet::new(),
            seen: HashSet::new(),
        };
        let mut q = db.prepare(
            "SELECT s.block,EXISTS(SELECT 1 FROM source_blocks sb
          JOIN main.notes n ON n.id=sb.note JOIN main.books b ON n.book=b.id
          WHERE sb.block=s.block AND sb.note<>s.note AND b.workspace IS ?2)
          FROM source_blocks s WHERE s.note=?1",
        )?;
        for entry in &plan.entries {
            let mut rows = q.query(params![entry.id, plan.workspace])?;
            while let Some(r) = rows.next()? {
                let old: String = r.get(0)?;
                if r.get::<_, bool>(1)?
                    || old.len() > 256
                    || old.contains('\0')
                    || ids.map.contains_key(&old)
                {
                    return Err(AMBIGUOUS);
                }
                let new = ids.fresh()?;
                ids.map.insert(old, new);
            }
        }
        Ok(ids)
    }
    fn fresh(&mut self) -> Result<String> {
        if self.used.len() >= 100000 {
            return Err(LARGE);
        }
        let mut check = self.db.prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM source_blocks WHERE block=?1
          UNION ALL SELECT 1 FROM main.notes WHERE source_id=?1
          UNION ALL SELECT 1 FROM main.books WHERE source_path=?1
          UNION ALL SELECT 1 FROM source_refs WHERE target=?1)",
        )?;
        for _ in 0..32 {
            let id = blocks::new_id(self.db, self.now)?;
            if !check.query_row([&id], |r| r.get::<_, bool>(0))? && self.used.insert(id.clone()) {
                return Ok(id);
            }
        }
        Err(AMBIGUOUS)
    }
    // The SQLite index also sees unknown nested objects carrying "ID".
    // An ID there must never survive as a second target on the copy.
    pub fn verify(&self, dest: i64) -> Result<()> {
        let mut q = self
            .db
            .prepare_cached("SELECT block FROM source_blocks WHERE note=?")?;
        let mut rows = q.query([dest])?;
        while let Some(row) = rows.next()? {
            if !self.used.contains(&row.get::<_, String>(0)?) {
                return Err(AMBIGUOUS);
            }
        }
        Ok(())
    }
    pub fn finish(self) -> Result<()> {
        if self.seen.len() != self.map.len() {
            return Err(AMBIGUOUS);
        }
        Ok(())
    }
    pub fn rewrite(
        &mut self,
        doc: &mut Value,
        title: &str,
        suffix: &str,
        tree: bool,
    ) -> Result<()> {
        let suffix = if doc["Properties"]["custom-sy-title-empty"] == "true" {
            ""
        } else {
            suffix
        };
        if let Some(mut rich) = crate::rich_title::read(doc)? {
            let before = rich.nodes.clone();
            for node in &mut rich.nodes {
                self.node(node, tree)?
            }
            if !suffix.is_empty() {
                rich.nodes.push(json!({"Type":"NodeText","Data":suffix}))
            }
            if before != rich.nodes {
                doc["DocumentTitle"]["content"] = json!(Value::Array(rich.nodes).to_string())
            }
        }
        self.node(doc, tree)?;
        let attrs = doc["Properties"].as_object_mut().ok_or(AMBIGUOUS)?;
        attrs.remove("scroll");
        if !suffix.is_empty() {
            siyuan::write_title(doc, &format!("{title}{suffix}"))?
        }
        Ok(())
    }
    fn node(&mut self, n: &mut Value, tree: bool) -> Result<()> {
        let kind = n["Type"].as_str().unwrap_or_default().to_owned();
        if kind == "NodeAttributeView" || n.get("AttributeViewID").is_some() {
            return Err(Error::Invalid("文档含数据库视图，暂无法安全复制关联数据"));
        }
        if kind == "NodeKramdownBlockIAL" {
            return Err(Error::Invalid("无法安全复制带独立块属性源的文档"));
        }
        if n.get("TableCellRich").is_some()
            && BLOCK
                .find_iter(&n.to_string())
                .any(|m| self.map.contains_key(m.as_str()))
        {
            return Err(Error::Invalid("富表格内存在需重连的块，暂不能无损复制"));
        }
        if blocks::is_block(n) {
            let new = match n.get("ID") {
                Some(Value::String(old)) if !old.is_empty() => {
                    if !self.seen.insert(old.clone())
                        || n["Properties"].get("id").is_some_and(|v| v != old)
                    {
                        return Err(AMBIGUOUS);
                    }
                    self.map.get(old).ok_or(AMBIGUOUS)?.clone()
                }
                None if n["Properties"].get("id").is_none() => self.fresh()?,
                _ => return Err(AMBIGUOUS),
            };
            n["ID"] = json!(new);
            if n["Properties"].is_null() {
                n["Properties"] = json!({})
            }
            let attrs = n["Properties"].as_object_mut().ok_or(AMBIGUOUS)?;
            attrs.insert("id".into(), json!(new));
            if tree {
                attrs.insert("updated".into(), json!(self.now));
            }
            attrs.retain(|k, _| {
                !matches!(k.as_str(), "custom-avs" | "av-names" | "custom-riff-decks")
                    && !k.starts_with("custom-sy-av-s-text")
            });
            if let Some(mapped) = attrs
                .get("tabs-active-id")
                .and_then(Value::as_str)
                .and_then(|id| self.map.get(id))
            {
                attrs.insert("tabs-active-id".into(), json!(mapped));
            }
        } else if n.get("ID").is_some() {
            return Err(AMBIGUOUS);
        }
        match kind.as_str() {
            "NodeTextMark" => {
                self.remap(n, "TextMarkBlockRefID");
                self.link(n, "TextMarkAHref");
            }
            "NodeBlockRefID" => self.remap(n, "Data"),
            "NodeLinkDest" => self.link(n, "Data"),
            "NodeBlockQueryEmbedScript" => {
                if let Some(script) = n["Data"].as_str() {
                    n["Data"] = json!(BLOCK.replace_all(script, |cap: &regex::Captures| {
                        self.map
                            .get(&cap[0])
                            .cloned()
                            .unwrap_or_else(|| cap[0].to_string())
                    }));
                }
            }
            _ => {}
        }
        if let Some(children) = n.get_mut("Children").and_then(Value::as_array_mut) {
            for child in children {
                self.node(child, tree)?
            }
        }
        Ok(())
    }
    fn remap(&self, n: &mut Value, key: &str) {
        if let Some(new) = n[key].as_str().and_then(|id| self.map.get(id)) {
            n[key] = json!(new)
        }
    }
    fn link(&self, n: &mut Value, key: &str) {
        if let Some(link) = n[key]
            .as_str()
            .and_then(|v| v.strip_prefix("siyuan://blocks/"))
        {
            let (id, tail) = link.split_at(link.find(['?', '#']).unwrap_or(link.len()));
            if let Some(new) = self.map.get(id) {
                n[key] = json!(format!("siyuan://blocks/{new}{tail}"))
            }
        }
    }
}
