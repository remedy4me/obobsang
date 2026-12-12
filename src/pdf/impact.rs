// Mirrors anno.ts removeAnno. Count distinct live blocks, never delete
// source text. Hidden notebooks are not opened for this scan.
use super::{Input, entries, stale};
use crate::{Error, Result, Store, assets::unescape};
use base64::{Engine, engine::general_purpose::STANDARD};
use rusqlite::params;
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

#[derive(Serialize, Default)]
pub struct Impact {
    pub blocks: usize,
    pub mentions: usize,
    pub archived: usize,
    pub hidden: bool,
    pub related: usize,
    pub token: String,
}
impl Impact {
    pub(super) fn affected(&self) -> bool {
        self.blocks > 0 || self.mentions > 0 || self.archived > 0 || self.hidden || self.related > 0
    }
}

fn matches(dest: &str, path: &str, id: &str, origin: Option<&str>) -> bool {
    let dest = dest.split('#').next().unwrap_or_default();
    let (base, query) = dest.split_once('?').unwrap_or((dest, ""));
    if query
        .split('&')
        .filter_map(|v| v.strip_prefix("box="))
        .any(|v| !v.is_empty() && origin != Some(unescape(v).as_str()))
    {
        return false;
    }
    let Some((p, key)) = base.rsplit_once('/') else {
        return false;
    };
    (p == path || unescape(p) == path) && (key == id || unescape(key) == id)
}
fn scan(root: &Value, found: &mut BTreeSet<String>, test: impl Fn(&str) -> bool) {
    let mut stack = vec![(root, "")];
    while let Some((node, parent)) = stack.pop() {
        let block = node["ID"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or(parent);
        let data = matches!(
            node["Type"].as_str(),
            Some("NodeFileAnnotationRefID" | "NodeLinkDest")
        )
        .then_some(&node["Data"]);
        if [
            Some(&node["TextMarkFileAnnotationRefID"]),
            Some(&node["TextMarkAHref"]),
            data,
        ]
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .any(&test)
        {
            found.insert(block.to_owned());
        }
        if let Some(children) = node["Children"].as_array() {
            stack.extend(children.iter().map(|c| (c, block)));
        }
    }
}
impl Store {
    pub fn pdf_impact(
        &self,
        id: i64,
        revision: i64,
        asset: i64,
        version: &str,
        annotation: &str,
    ) -> Result<Impact> {
        let tx = self.0.unchecked_transaction()?;
        let input = self.pdf_input(id, revision, asset)?;
        if input.version != version {
            return Err(stale());
        }
        let result = self.impact(&input, annotation)?;
        tx.commit()?;
        Ok(result)
    }
    pub(super) fn impact(&self, input: &Input, annotation: &str) -> Result<Impact> {
        let (_, items) = entries(&input.raw)?;
        let item = items.get(annotation).ok_or_else(stale)?;
        let mut impact = Impact {
            related: item.ids.as_ref().map_or(0, Vec::len),
            ..Impact::default()
        };
        let workspace: Option<i64> = if input.asset < 0 {
            None
        } else {
            Some(self.0.query_row(
                "SELECT workspace FROM current_resources WHERE id=?",
                [input.asset],
                |r| r.get(0),
            )?)
        };
        let mut hash = Sha256::new();
        hash.update(input.version.as_bytes());
        hash.update(annotation.as_bytes());
        impact.hidden=self.0.query_row("SELECT EXISTS(SELECT 1 FROM main.books b JOIN book_flags f ON f.book=b.id WHERE b.workspace=? AND (f.closed OR f.trashed))",[workspace],|r|r.get(0))?;
        let mut stmt=self.0.prepare(
            "SELECT n.id,n.revision,n.trash,n.structure,n.body,n.title,b.source_path FROM notes n JOIN books b ON b.id=n.book
            WHERE (n.id=?1 OR b.workspace=?2) AND
            (instr(n.structure,?3) OR instr(n.structure,'FileAnnotationRefID') OR instr(n.structure,'DocumentTitle')
            OR instr(n.structure,'NodeLinkDest') OR instr(n.structure,'TextMarkAHref') OR instr(n.body,?3) OR instr(n.title,?3))
            ORDER BY n.id")?;
        let mut rows = stmt.query(params![input.note, workspace, annotation])?;
        while let Some(row) = rows.next()? {
            let id: i64 = row.get(0)?;
            let revision: i64 = row.get(1)?;
            let trash: bool = row.get(2)?;
            let raw = row
                .get_ref(3)?
                .as_str_or_null()
                .map_err(|_| Error::Invalid("无法检查文档引用"))?
                .unwrap_or_default();
            let body = row.get_ref(4)?.as_str().map_err(|_| stale())?;
            let title = row.get_ref(5)?.as_str().map_err(|_| stale())?;
            let mut possible =
                raw.contains(annotation) || body.contains(annotation) || title.contains(annotation);
            if !possible
                && !raw.contains("DocumentTitle")
                && !raw.contains("\\u")
                && !raw.contains('%')
            {
                continue;
            }
            let mut found = BTreeSet::new();
            if !raw.is_empty() {
                let tree: Value = serde_json::from_str(raw.trim_start_matches('\u{feff}'))
                    .map_err(|_| Error::Invalid("引用来源损坏，无法确认删除"))?;
                let title = if tree.get("DocumentTitle").is_some() {
                    crate::rich_title::read(&tree)?
                } else {
                    None
                };
                let origin: Option<String> = row.get(6)?;
                let check = |dest: &str| matches(dest, &input.path, annotation, origin.as_deref());
                scan(&tree, &mut found, check);
                if let Some(title) = title {
                    let wrapper = json!({"ID":tree["ID"],"Children":title.nodes});
                    scan(&wrapper, &mut found, check);
                }
                possible |= !found.is_empty();
            }
            // Resolve each matching document's effective path independently.
            if !possible
                || self
                    .assets(id)?
                    .iter()
                    .find(|a| a.path == input.path)
                    .map(|a| a.id)
                    != Some(input.asset)
            {
                continue;
            }
            hash.update(json!([id, revision, trash, found]).to_string());
            if trash {
                impact.archived += 1;
            } else if found.is_empty() {
                impact.mentions += 1;
            } else {
                impact.blocks += found.len();
            }
        }
        let args = params![input.note, workspace, annotation];
        impact.archived+=self.0.query_row(
            "WITH scope AS (SELECT n.id,n.source,n.structure FROM notes n JOIN books b ON n.book=b.id WHERE n.id=?1 OR b.workspace=?2)
            SELECT (SELECT count(*) FROM history h JOIN scope s ON h.note=s.id WHERE instr(h.structure,?3) OR instr(h.body,?3) OR instr(h.title,?3))
                + (SELECT count(*) FROM scope WHERE source IS NOT structure AND instr(source,?3))",args,|r|r.get::<_,usize>(0))?;
        if self.0.table_exists(None, "native_history")? {
            impact.archived+=self.0.query_row("SELECT count(*) FROM native_history h JOIN books b ON h.book=b.id WHERE b.workspace=? AND instr(h.raw,?)",params![workspace,annotation],|r|r.get::<_,usize>(0))?;
        }
        hash.update(serde_json::to_vec(&impact).map_err(|_| stale())?);
        impact.token = STANDARD.encode(hash.finalize());
        Ok(impact)
    }
}
