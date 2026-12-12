//! Copy a bounded snapshot of public SiYuan fields only. User statements
//! cannot run here. The source is accessed solely with static, bound SQL.
use super::{Projection, SIZE};
use crate::{
    Error, Result,
    api::{
        Document,
        bookmarks::{normalize, walk},
        children::{abbreviation, container, kind, standard_md, subtype},
        fulltext::index::{Block, sort},
        order::{children, id, is_block},
        valid,
    },
    attributes::decode,
    rich_title, siyuan,
};
use rusqlite::{Connection, params};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::time::Instant;
const INVALID: Error = Error::Invalid("可见文档缺少唯一的原生块标识或结构不完整");

pub(super) const SCHEMA:&str="
 CREATE TABLE blocks(id,parent_id,root_id,hash,box,path,hpath,name,alias,memo,tag,content,fcontent,markdown,length,type,subtype,ial,sort,created,updated);
 CREATE UNIQUE INDEX block_key ON blocks(id);
 CREATE TABLE refs(id,def_block_id,def_block_parent_id,def_block_root_id,def_block_path,block_id,root_id,box,path,content,markdown,type);
 CREATE TABLE attributes(id,name,value,type,block_id,root_id,box,path);
 CREATE TABLE spans(id,block_id,root_id,box,path,content,markdown,type,ial);
";
// Temporary structural parents differ from the heading parents in blocks.
// This lookup contains no source row ids and is dropped before user SQL.
const LOOKUP: &str = "CREATE TABLE parents(id PRIMARY KEY,parent) WITHOUT ROWID";
const RESOLVE: &str = "
 UPDATE refs SET (def_block_parent_id,def_block_root_id,def_block_path)=(p.parent,b.root_id,b.path)
 FROM parents p JOIN blocks b ON b.id=p.id WHERE refs.def_block_id=b.id;
 DROP TABLE parents;
 CREATE INDEX ref_target ON refs(def_block_id);
 CREATE INDEX ref_source ON refs(block_id);
 CREATE INDEX attr_source ON attributes(block_id);
 CREATE INDEX span_source ON spans(block_id);
";

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}
fn ial(node: &Value) -> String {
    let Some(fields) = node["Properties"].as_object() else {
        return String::new();
    };
    let mut out = String::new();
    for (key, val) in fields {
        if let Some(s) = val.as_str() {
            if out.is_empty() {
                out.push_str("{:")
            }
            out.push(' ');
            out.push_str(key);
            out.push_str("=\"");
            out.push_str(s);
            out.push('"')
        }
    }
    if !out.is_empty() {
        out.push('}')
    }
    out
}
// Lute's FormatNode used for the hash serializes marks as spans,
// whereas the public markdown column uses the exported Markdown.
fn format_for_hash(node: &Value) -> Option<String> {
    if !matches!(kind(node), "NodeHeading" | "NodeParagraph")
        || !children(node).iter().any(|n| kind(n) == "NodeTextMark")
    {
        return None;
    }
    let mut out = String::new();
    if kind(node) == "NodeHeading" {
        out.push_str(&"#".repeat(node["HeadingLevel"].as_u64()?.clamp(1, 6) as usize));
        out.push(' ');
    }
    for part in children(node) {
        if kind(part) != "NodeTextMark" {
            out.push_str(&standard_md(part));
            continue;
        }
        let ty = text(&part["TextMarkType"]);
        out.push_str(&format!(r#"<span data-type="{ty}""#));
        for mark in ty.split_whitespace() {
            match mark {
                "block-ref" => out.push_str(&format!(
                    r#" data-subtype="{}" data-id="{}""#,
                    text(&part["TextMarkBlockRefSubtype"]),
                    text(&part["TextMarkBlockRefID"])
                )),
                "a" => {
                    out.push_str(&format!(r#" data-href="{}""#, text(&part["TextMarkAHref"])));
                    if let Some(title) = part["TextMarkATitle"].as_str().filter(|s| !s.is_empty()) {
                        out.push_str(&format!(r#" data-title="{title}""#));
                    }
                }
                _ => {}
            }
        }
        out.push('>');
        out.push_str(text(&part["TextMarkTextContent"]));
        out.push_str("</span>");
    }
    Some(out)
}

fn digest(parts: &[&str]) -> String {
    let mut hash = Sha256::new();
    for part in parts {
        hash.update(part.as_bytes())
    }
    let h = hash.finalize();
    format!("{:02x}{:02x}{:02x}{:x}", h[0], h[1], h[2], h[3] >> 4)
}

struct Budget {
    deadline: Instant,
    rows: usize,
    bytes: usize,
}
impl Budget {
    fn charge(&mut self, bytes: usize) -> Result<()> {
        self.rows += 1;
        self.bytes = self.bytes.checked_sub(bytes + 256).ok_or(SIZE)?;
        if self.rows > 75_000 || Instant::now() > self.deadline {
            return Err(SIZE);
        }
        Ok(())
    }
    fn key(&self, block: &str, ty: &str) -> String {
        format!(
            "{}-{}",
            &block[..14],
            digest(&[block, ty, &self.rows.to_string()])
        )
    }
}
struct Copy<'a> {
    db: &'a Connection,
    doc: &'a Document,
    path: String,
    hpath: String,
}
impl Copy<'_> {
    fn block(&self, budget: &mut Budget, node: &Value, parent: &str) -> Result<()> {
        let key = id(node);
        let root = id(&self.doc.root);
        let prop = |name: &str| decode(text(&node["Properties"][name]));
        let b = Block::new(node, parent, &self.doc.title);
        let length = if container(node) {
            b.first.chars().count()
        } else {
            b.content.chars().count()
        };
        let markdown = if kind(node) == "NodeDocument" {
            String::new()
        } else {
            normalize(&standard_md(node))
        };
        let fields = ial(node);
        let typ = abbreviation(node);
        let hash = digest(&[
            &self.doc.book,
            &self.path,
            &self.hpath,
            &fields,
            format_for_hash(node).as_deref().unwrap_or(&markdown),
            parent,
        ]);
        budget.charge(
            self.path.len()
                + self.hpath.len()
                + b.content.len()
                + b.first.len()
                + b.tag.len()
                + fields.len() * 2
                + markdown.len(),
        )?;
        self.db
            .prepare_cached("INSERT INTO blocks VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)")?
            .execute(params![
                key,
                parent,
                root,
                hash,
                self.doc.book,
                self.path,
                self.hpath,
                prop("name"),
                prop("alias"),
                prop("memo"),
                b.tag,
                b.content,
                b.first,
                markdown,
                length,
                typ,
                subtype(node),
                fields,
                sort(kind(node)),
                &key[..14],
                prop("updated")
            ])
            .map_err(|e| {
                if e.sqlite_error_code() == Some(rusqlite::ErrorCode::ConstraintViolation) {
                    INVALID
                } else {
                    e.into()
                }
            })?;
        if let Some(props) = node["Properties"].as_object() {
            for (name, val) in props {
                if !name.starts_with("custom-")
                    && !matches!(
                        name.as_str(),
                        "name" | "alias" | "memo" | "bookmark" | "fold" | "heading-fold" | "style"
                    )
                {
                    continue;
                }
                let value = decode(text(val));
                budget.charge(self.path.len() + name.len() + value.len())?;
                self.db
                    .prepare_cached("INSERT INTO attributes VALUES(?,?,?,'b',?,?,?,?)")?
                    .execute(params![
                        budget.key(key, "a"),
                        name,
                        value,
                        key,
                        root,
                        self.doc.book,
                        self.path
                    ])?;
            }
        }
        Ok(())
    }
    fn inline(&self, budget: &mut Budget, node: &Value, parent: &str) -> Result<()> {
        let owner = if is_block(node) && valid(id(node)) && kind(node) != "NodeKramdownBlockIAL" {
            self.db
                .prepare_cached("INSERT INTO parents VALUES(?,?)")?
                .execute((id(node), parent))?;
            id(node)
        } else {
            parent
        };
        if matches!(kind(node), "NodeTextMark" | "NodeImage") && valid(owner) {
            let root = id(&self.doc.root);
            let mark = text(&node["TextMarkType"]);
            let (typ, content) = if kind(node) == "NodeImage" {
                (
                    "img".to_owned(),
                    children(node)
                        .iter()
                        .filter(|c| kind(c) == "NodeLinkText")
                        .map(|c| text(&c["Data"]))
                        .collect(),
                )
            } else {
                (format!("textmark {mark}"), siyuan::mark_text(node))
            };
            let markdown = normalize(&standard_md(node));
            let fields = ial(node);
            budget.charge(
                self.path.len() + content.len() + markdown.len() + fields.len() + typ.len(),
            )?;
            self.db
                .prepare_cached("INSERT INTO spans VALUES(?,?,?,?,?,?,?,?,?)")?
                .execute(params![
                    budget.key(owner, "s"),
                    owner,
                    root,
                    self.doc.book,
                    self.path,
                    content.trim_end_matches('\u{200d}'),
                    markdown,
                    typ,
                    fields
                ])?;
            let target = text(&node["TextMarkBlockRefID"]);
            if mark.split_whitespace().any(|t| t == "block-ref") && valid(target) {
                let anchor = text(&node["TextMarkTextContent"]);
                budget.charge(self.path.len() + anchor.len() + markdown.len())?;
                self.db
                    .prepare_cached("INSERT INTO refs VALUES(?,?,'','','',?,?,?,?,?,?,'textmark')")?
                    .execute(params![
                        budget.key(owner, "r"),
                        target,
                        owner,
                        root,
                        self.doc.book,
                        self.path,
                        anchor,
                        markdown
                    ])?;
            }
        }
        for child in children(node) {
            self.inline(budget, child, owner)?
        }
        Ok(())
    }
}

impl Projection {
    pub(super) fn populate(&mut self, source: &Connection, deadline: Instant) -> Result<()> {
        let tx = self.db.transaction()?;
        tx.execute_batch(LOOKUP)?;
        let mut budget = Budget {
            deadline,
            rows: 0,
            bytes: 24 << 20,
        };
        let mut bytes = 64usize << 20;
        let mut q=source.prepare(
 "SELECT n.structure,n.title,coalesce(b.source_path,'local-'||b.id),n.parent FROM notes n
 JOIN books b ON b.id=n.book
 LEFT JOIN resources r ON r.workspace=b.workspace AND r.path=b.source_path||'/.siyuan/conf.json'
 WHERE n.trash=0 AND n.structure IS NOT NULL
 AND coalesce(json_extract(CAST(coalesce(r.edited,r.data) AS TEXT),'$.closed'),0)=0
 AND coalesce(json_extract(CAST(coalesce(r.edited,r.data) AS TEXT),'$.encrypted'),0)=0"
 )?;
        let mut rows = q.query([])?;
        while let Some(r) = rows.next()? {
            let raw = r.get_ref(0)?.as_str().map_err(|_| INVALID)?;
            if raw.len() > 2 << 20 || Instant::now() > deadline {
                return Err(SIZE);
            }
            bytes = bytes.checked_sub(raw.len()).ok_or(SIZE)?;
            let doc = Document {
                root: serde_json::from_str(raw.trim_start_matches('\u{feff}'))
                    .map_err(|_| INVALID)?,
                title: r.get(1)?,
                book: r.get(2)?,
                parent: r.get(3)?,
                book_name: String::new(),
            };
            let root = id(&doc.root);
            if !valid(root) || root == doc.book {
                continue;
            }
            let copy = Copy {
                db: &tx,
                doc: &doc,
                path: doc.path(source, false)?,
                hpath: doc.path(source, true)?,
            };
            walk(&doc.root, "", &mut |node, parent| {
                copy.block(&mut budget, node, parent)
            })?;
            if let Some(title) = rich_title::read(&doc.root)? {
                for node in &title.nodes {
                    copy.inline(&mut budget, node, root)?
                }
            }
            copy.inline(&mut budget, &doc.root, "")?;
        }
        tx.execute_batch(RESOLVE)?;
        tx.commit()?;
        self.db.flush_prepared_statement_cache();
        Ok(())
    }
}
