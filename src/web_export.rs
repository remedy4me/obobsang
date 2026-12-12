//! Offline, static single-file export. Untrusted values can only become
//! escaped text or a typed placeholder. No source HTML is accepted.
mod assets;
mod math;
mod render;
use crate::{Error, Result, Store};
use base64::{Engine, engine::general_purpose::STANDARD};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use sha2_10::{Digest, Sha256};
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    io::Write,
    path::{Path, PathBuf},
};

const LARGE: Error =
    Error::Invalid("网页导出最多 256 篇文档、16 MiB 原文、10 万个节点，请缩小范围");
const STALE: Error = Error::Invalid("文档、目录、笔记本或资源已变化，请重新预览");
const OUTPUT: Error = Error::Invalid("生成的网页超过 64 MiB，请减少文档或图片");
#[derive(Debug, Serialize)]
pub struct Page {
    pub title: String,
    pub depth: usize,
    pub headings: usize,
}
#[derive(Debug, Serialize)]
pub struct Image {
    pub path: String,
    pub document: usize,
    pub bytes: usize,
    pub count: usize,
    pub scope: &'static str,
    #[serde(skip)]
    asset: i64,
}
#[derive(Debug, Default, Serialize)]
pub struct Preview {
    pub token: String,
    pub pages: Vec<Page>,
    pub images: Vec<Image>,
    pub domains: BTreeSet<String>,
    pub blocked: usize,
    pub unresolved: usize,
    pub formulas: usize,
    pub simplified: usize,
}
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Options {
    pub tree: bool,
    pub token: String,
    pub images: Vec<usize>,
    pub links: bool,
    pub toc: bool,
}
enum Piece {
    Html(String),
    Image(usize, String),
    Reference(String, String),
    External(String, String),
    Formula(usize),
}
struct Heading {
    title: String,
    level: usize,
    target: usize,
}
#[derive(Default)]
struct Layout {
    report: Preview,
    parts: Vec<Piece>,
    contents: Vec<Heading>,
    ids: HashMap<String, Option<usize>>,
    formulas: Vec<crate::math::Formula>,
    targets: usize,
    nodes: usize,
    bytes: usize,
}
impl Layout {
    fn html(&mut self, text: &str) {
        self.bytes += text.len();
        if let Some(Piece::Html(current)) = self.parts.last_mut() {
            current.push_str(text)
        } else {
            self.parts.push(Piece::Html(text.into()))
        }
    }
    fn anchor(&mut self, id: &str) -> usize {
        self.targets += 1;
        if !id.is_empty() {
            self.ids
                .entry(id.to_owned())
                .and_modify(|old| *old = None)
                .or_insert(Some(self.targets));
        }
        self.targets
    }
    fn formula(&mut self, source: &str, display: bool) {
        self.parts.push(Piece::Formula(self.formulas.len()));
        self.formulas.push(crate::math::Formula {
            source: source.to_owned(),
            display,
        });
    }
}
fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            '\n' | '\t' | '\r' => out.push(c),
            c if c.is_control() => out.push('�'),
            _ => out.push(c),
        }
    }
    out
}
impl Store {
    pub fn preview_html(&self, id: i64, revision: i64, tree: bool) -> Result<Preview> {
        let _tx = self.0.unchecked_transaction()?;
        Ok(self.layout(id, revision, tree)?.report)
    }
    // Capture the approved data from the same read snapshot as the plan.
    // Release the database before invoking any formula workers or writing.
    pub fn prepare_html(&self, id: i64, revision: i64, options: Options) -> Result<HtmlJob> {
        let _tx = self.0.unchecked_transaction()?;
        let layout = self.layout(id, revision, options.tree)?;
        if layout.report.token != options.token {
            return Err(STALE);
        }
        let images = assets::approved(&self.0, &layout.report.images, &options.images)?;
        Ok(HtmlJob {
            layout,
            images,
            options,
        })
    }
    fn layout(&self, id: i64, revision: i64, tree: bool) -> Result<Layout> {
        let db = &self.0;
        let (book, version, parent): (i64, i64, Option<i64>) = db
            .query_row(
                "SELECT n.book,coalesce(f.version,0),n.parent FROM notes n
                 JOIN books b ON b.id=n.book LEFT JOIN book_flags f ON f.book=b.id
                 WHERE n.id=? AND n.revision=? AND n.trash=0",
                params![id, revision],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?
            .ok_or(STALE)?;
        let mut digest = Sha256::new();
        digest.update(format!("html-v1/{id}/{revision}/{tree}/{book}/{version}"));
        let mut current = parent;
        let mut ancestors = HashSet::new();
        while let Some(key) = current {
            if key == id || !ancestors.insert(key) || ancestors.len() > 128 {
                return Err(STALE);
            }
            current = db
                .query_row(
                    "SELECT parent FROM notes WHERE id=? AND book=? AND trash=0",
                    params![key, book],
                    |r| r.get(0),
                )
                .optional()?
                .ok_or(STALE)?;
            digest.update(key.to_le_bytes());
        }
        let mut list = db.prepare(
            "SELECT id FROM notes WHERE book=? AND parent=? AND trash=0
             ORDER BY position,title,id LIMIT 257",
        )?;
        let mut read = db.prepare(
            "SELECT revision,title,length(CAST(coalesce(structure,body) AS BLOB)),
                    structure IS NOT NULL,source_id IS NOT NULL
             FROM notes WHERE id=? AND book=? AND trash=0",
        )?;
        let mut stack = vec![(id, 0usize)];
        let mut bytes = 0;
        let mut layout = Layout::default();
        let mut seen = HashSet::new();
        while let Some((key, depth)) = stack.pop() {
            if !seen.insert(key) || depth + ancestors.len() > 128 || seen.len() > 256 {
                return Err(LARGE);
            }
            let (rev, title, size, native, imported): (i64, String, usize, bool, bool) = read
                .query_row(params![key, book], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
                })?;
            bytes += size + title.len();
            if bytes > 16 << 20 {
                return Err(LARGE);
            }
            digest.update(format!("/{key}/{depth}/{rev}/{native}/{title:?}"));
            let title = if title.is_empty() {
                "未命名文档".into()
            } else {
                title
            };
            let mut page = Page {
                depth,
                title,
                headings: 0,
            };
            if native {
                let doc = self.read_document(key, rev, false)?;
                serde_json::to_writer(&mut digest, &doc).map_err(|_| STALE)?;
                let mut renderer = render::Renderer::new(&mut layout, db, key);
                renderer.document(&doc, &mut page)?;
            } else {
                if imported {
                    return Err(Error::Invalid("缺少文档块结构，无法安全导出"));
                }
                let note = self.get(key)?;
                digest.update(note.body.as_bytes());
                let target = layout.anchor("");
                layout.contents.push(Heading {
                    title: page.title.clone(),
                    level: depth,
                    target,
                });
                layout.html(&format!(
                    "<article id=\"s{target}\"><h1>{}</h1><div class=\"plain\">{}</div></article>",
                    escape(&page.title),
                    escape(&note.body)
                ));
            }
            if layout.bytes > 32 << 20 || layout.report.domains.len() > 1024 {
                return Err(Error::Invalid(
                    "排版内容超过 32 MiB 或外部域名超过 1024 项，请缩小范围",
                ));
            }
            layout.report.pages.push(page);
            if tree {
                let children = list
                    .query_map(params![book, key], |r| r.get::<_, i64>(0))?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                if children.len() + stack.len() + seen.len() > 256 {
                    return Err(LARGE);
                }
                stack.extend(children.into_iter().rev().map(|child| (child, depth + 1)));
            }
        }
        let report = &mut layout.report;
        for file in &report.images {
            digest.update(format!(
                "i{}/{}/{}/{}/{:?}",
                file.asset, file.document, file.bytes, file.count, file.path
            ));
        }
        report.unresolved = layout
            .parts
            .iter()
            .filter(|part| match part {
                Piece::Reference(id, _) => !matches!(layout.ids.get(id), Some(Some(_))),
                _ => false,
            })
            .count();
        report.formulas = layout.formulas.len();
        report.token = format!("{:x}", digest.finalize());
        Ok(layout)
    }
}
pub struct HtmlJob {
    layout: Layout,
    options: Options,
    images: HashMap<usize, String>,
}
impl HtmlJob {
    pub fn render(self) -> Result<String> {
        let Layout {
            report,
            parts,
            contents,
            ids,
            formulas,
            ..
        } = self.layout;
        let css = include_str!("web_export/page.css").replace("\r\n", "\n");
        let style_hash = STANDARD.encode(Sha256::digest(css.as_bytes()));
        let mut output = format!(
            r#"<!doctype html>
<html lang="zh-CN"><head><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; img-src data:; style-src 'sha256-{style_hash}'; base-uri 'none'; form-action 'none'; object-src 'none'">
<meta name="referrer" content="no-referrer">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>{}</title><style>{}</style></head><body id="top"><main>"#,
            escape(&report.pages[0].title),
            css
        );
        if self.options.toc && contents.len() > 1 {
            output.push_str("<nav aria-label=\"目录\"><h2>目录</h2><ol>");
            for entry in contents {
                output.push_str(&format!(
                    "<li class=\"l{}\"><a href=\"#s{}\">{}</a></li>",
                    entry.level.min(6),
                    entry.target,
                    escape(&entry.title)
                ));
            }
            output.push_str("</ol></nav>");
        }
        let equations = math::render(&formulas);
        for part in parts {
            match part {
                Piece::Html(text) => output.push_str(&text),
                Piece::Image(index, alt) => {
                    if let Some(data) = self.images.get(&index) {
                        output.push_str("<img alt=\"");
                        output.push_str(&alt);
                        output.push_str("\" src=\"");
                        output.push_str(data);
                        output.push_str("\">");
                    } else {
                        output.push_str(&format!("<span class=\"omitted\">[图片 · {alt}]</span>"))
                    }
                }
                Piece::External(href, text) => {
                    if self.options.links {
                        output.push_str(&format!(
                            "<a href=\"{}\" rel=\"noreferrer noopener nofollow\">{text}</a>",
                            escape(&href)
                        ));
                    } else {
                        output.push_str(&text)
                    }
                }
                Piece::Reference(target, text) => {
                    if let Some(Some(anchor)) = ids.get(&target) {
                        output.push_str(&format!("<a href=\"#s{anchor}\">{text}</a>"));
                    } else {
                        output.push_str(&format!("<span class=\"omitted\">{text}〔未收录〕</span>"))
                    }
                }
                Piece::Formula(index) => {
                    if let Some(Some(math)) = equations.get(index) {
                        output.push_str(math)
                    } else {
                        let formula = &formulas[index];
                        let tag = if formula.display { "pre" } else { "code" };
                        output.push_str(&format!(
                            "<{tag} class=\"tex\">{}</{tag}>",
                            escape(&formula.source)
                        ));
                    }
                }
            }
            if output.len() > 64 << 20 {
                return Err(OUTPUT);
            }
        }
        output.push_str("<footer><a href=\"#top\">返回顶部 ↑</a></footer></main></body></html>\n");
        if output.len() > 64 << 20 {
            return Err(OUTPUT);
        }
        Ok(output)
    }
    pub fn save(self, dir: &Path) -> Result<PathBuf> {
        let html = self.render()?;
        std::fs::create_dir_all(dir)?;
        if !dir.symlink_metadata()?.is_dir() {
            return Err(Error::Invalid("网页导出目录不能使用链接"));
        }
        let path = dir.join(format!("page-{}.html", uuid::Uuid::new_v4()));
        let mut temp = tempfile::NamedTempFile::new_in(dir)?;
        temp.write_all(html.as_bytes())?;
        temp.as_file().sync_all()?;
        temp.persist_noclobber(&path).map_err(|e| e.error)?;
        Ok(path)
    }
}
