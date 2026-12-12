use super::{Heading, LARGE, Layout, Page, Piece, assets, escape};
use crate::{Error, Result, siyuan::decode_entities};
use rusqlite::Connection;
use serde_json::Value;
use std::collections::HashMap;
use url::{Host, Url};

fn field<'a>(node: &'a Value, key: &str) -> &'a str {
    node[key].as_str().unwrap_or_default()
}
fn kind(n: &Value) -> &str {
    field(n, "Type")
}
fn data(n: &Value) -> &str {
    field(n, "Data")
}
fn children(n: &Value) -> &[Value] {
    n["Children"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
}
fn child<'a>(n: &'a Value, key: &str) -> &'a str {
    children(n)
        .iter()
        .find(|v| kind(v) == key)
        .map(data)
        .unwrap_or_default()
}
fn label(s: &str, default: &str) -> String {
    escape(if s.trim().is_empty() { default } else { s })
}

fn external(raw: &str) -> Option<Url> {
    if raw.len() > 4096
        || !raw.starts_with("https://") && !raw.starts_with("http://")
        || raw.contains('\\')
        || raw.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return None;
    }
    let authority = raw.split_once("://")?.1.split(['/', '?', '#']).next()?;
    if authority.is_empty() || authority.contains(['%', '@']) {
        return None;
    }
    let url = Url::parse(raw).ok()?;
    if !url.username().is_empty() || url.password().is_some() || url.port().is_some() {
        return None;
    }
    let Host::Domain(domain) = url.host()? else {
        return None;
    };
    let (name, tld) = domain.rsplit_once('.')?;
    if name.is_empty()
        || domain.split('.').any(|s| {
            s.is_empty()
                || s.starts_with('-')
                || s.ends_with('-')
                || !s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
        })
        || tld.len() < 2
        || matches!(
            tld,
            "local" | "localhost" | "internal" | "lan" | "home" | "localdomain" | "arpa"
        )
    {
        return None;
    }
    Some(url)
}
// A simple authoritative cell can supersede a stale projection. Apply the
// same privacy screen as Markdown export. Never print rich source verbatim.
fn simple_cell(source: &str) -> Option<String> {
    use pulldown_cmark::{Event, Parser, Tag, TagEnd};
    let safe = crate::markdown::simple_cell(source)?;
    let mut out = String::new();
    for event in Parser::new(&safe) {
        match event {
            Event::Start(Tag::Paragraph) => {}
            Event::End(TagEnd::Paragraph) => out.push_str("<br>"),
            Event::Start(Tag::List(Some(start))) => {
                out.push_str(&format!("<ol start=\"{start}\">"))
            }
            Event::Start(Tag::List(None)) => out.push_str("<ul>"),
            Event::End(TagEnd::List(ordered)) => {
                out.push_str(if ordered { "</ol>" } else { "</ul>" })
            }
            Event::Start(Tag::Item) => out.push_str("<li>"),
            Event::End(TagEnd::Item) => out.push_str("</li>"),
            Event::Start(Tag::Strong) => out.push_str("<strong>"),
            Event::End(TagEnd::Strong) => out.push_str("</strong>"),
            Event::Start(Tag::Emphasis) => out.push_str("<em>"),
            Event::End(TagEnd::Emphasis) => out.push_str("</em>"),
            Event::SoftBreak | Event::HardBreak => out.push_str("<br>"),
            Event::Text(s) => out.push_str(&escape(&s)),
            _ => return None,
        }
    }
    if out.ends_with("<br>") {
        out.truncate(out.len() - 4)
    }
    Some(out)
}
fn heading_text(n: &Value, out: &mut String) {
    if out.len() > 512 {
        return;
    }
    match kind(n) {
        "NodeTextMark" => out.push_str(&decode_entities(field(
            n,
            if field(n, "TextMarkType")
                .split_whitespace()
                .any(|s| s == "inline-math")
            {
                "TextMarkInlineMathContent"
            } else {
                "TextMarkTextContent"
            },
        ))),
        "NodeText"
        | "NodeLinkText"
        | "NodeEmojiUnicode"
        | "NodeCodeSpanContent"
        | "NodeBlockRefText"
        | "NodeBlockRefDynamicText" => out.push_str(data(n)),
        _ => {
            for c in children(n) {
                heading_text(c, out)
            }
        }
    }
}

pub(super) struct Renderer<'a> {
    out: &'a mut Layout,
    db: &'a Connection,
    note: i64,
    paths: HashMap<String, Option<usize>>,
    depth: usize,
}
impl<'a> Renderer<'a> {
    pub fn new(out: &'a mut Layout, db: &'a Connection, note: i64) -> Self {
        Self {
            out,
            db,
            note,
            paths: HashMap::new(),
            depth: 0,
        }
    }
    pub fn document(&mut self, doc: &Value, page: &mut Page) -> Result<()> {
        self.depth = page.depth;
        let target = self.out.anchor(field(doc, "ID"));
        self.out.contents.push(Heading {
            title: page.title.clone(),
            level: page.depth,
            target,
        });
        let first = self.out.contents.len();
        self.out.html(&format!("<article id=\"s{target}\"><h1>"));
        if let Some(rich) = crate::rich_title::read(doc)?
            && !rich.nodes.is_empty()
        {
            for node in rich.nodes {
                self.node(&node, false)?
            }
        } else {
            self.out.html(&escape(&page.title))
        }
        self.out.html("</h1>");
        self.body(doc, false)?;
        self.out.html("</article>");
        page.headings = self.out.contents.len() - first;
        Ok(())
    }
    fn body(&mut self, node: &Value, header: bool) -> Result<()> {
        for child in children(node) {
            self.node(child, header)?
        }
        Ok(())
    }
    fn reference(&mut self, target: &str, text: &str) {
        self.out
            .parts
            .push(Piece::Reference(target.to_owned(), label(text, "块引用")));
    }
    fn link(&mut self, raw: &str, text: &str) {
        if let Some(link) = raw.strip_prefix("siyuan://blocks/") {
            self.reference(link.split(['?', '#']).next().unwrap_or_default(), text);
        } else if let Some(url) = external(raw) {
            let domain = url.domain().unwrap_or_default();
            self.out.report.domains.insert(domain.to_owned());
            self.out
                .parts
                .push(Piece::External(url.to_string(), label(text, domain)));
        } else {
            self.out.report.blocked += 1;
            self.out.html(&label(text, "〔链接未导出〕"));
        }
    }
    fn image(&mut self, raw: &str, alt: &str) -> Result<()> {
        let mut candidate = None;
        if let Some(path) = assets::path(raw) {
            if let Some(cached) = self.paths.get(raw) {
                candidate = *cached
            } else {
                let report = &mut self.out.report;
                if self.paths.len() >= 512 || report.images.len() >= 1024 {
                    return Err(Error::Invalid("图片路径过多，请缩小导出范围"));
                }
                // Older workspaces can contain both the literal percent form
                // and its decoded path. Do not guess between the two.
                if (raw == path
                    || assets::resolve(self.db, self.note, report.pages.len(), raw)?.is_none())
                    && let Some(image) =
                        assets::resolve(self.db, self.note, report.pages.len(), &path)?
                {
                    candidate = Some(report.images.len());
                    report.images.push(image);
                }
                self.paths.insert(raw.to_owned(), candidate);
            }
        }
        if let Some(index) = candidate {
            self.out.report.images[index].count += 1;
            self.out.parts.push(Piece::Image(index, label(alt, "插图")));
        } else {
            self.out.report.blocked += 1;
            self.out.html(&format!(
                "<span class=\"omitted\">[图片 · {}]</span>",
                label(alt, "未收录")
            ));
        }
        Ok(())
    }
    fn mark(&mut self, n: &Value) {
        let has = |key: &str| {
            field(n, "TextMarkType")
                .split_whitespace()
                .any(|s| s == key)
        };
        let tags = [
            "strong", "em", "u", "s", "code", "mark", "sub", "sup", "kbd",
        ];
        for tag in tags.into_iter().filter(|s| has(s)) {
            self.out.html(&format!("<{tag}>"))
        }
        let text = decode_entities(field(n, "TextMarkTextContent"));
        if has("inline-math") {
            self.out.formula(
                &decode_entities(field(n, "TextMarkInlineMathContent")),
                false,
            )
        } else if has("block-ref") {
            self.reference(field(n, "TextMarkBlockRefID"), &text)
        } else if has("a") {
            self.link(&decode_entities(field(n, "TextMarkAHref")), &text)
        } else if has("tag") {
            self.out
                .html(&format!("<span class=\"tag\">#{}</span>", escape(&text)))
        } else {
            self.out.html(&escape(&text))
        }
        for tag in tags.into_iter().rev().filter(|s| has(s)) {
            self.out.html(&format!("</{tag}>"))
        }
    }
    fn node(&mut self, node: &Value, header: bool) -> Result<()> {
        self.out.nodes += 1;
        if self.out.nodes > 100000 || self.out.bytes > 32 << 20 {
            return Err(LARGE);
        }
        let k = kind(node);
        let mut anchor = String::new();
        if crate::blocks::is_block(node) {
            let target = self.out.anchor(field(node, "ID"));
            anchor = format!(" id=\"s{target}\"");
            if k == "NodeHeading" {
                let level = node["HeadingLevel"].as_u64().unwrap_or(1).clamp(1, 6) as usize;
                let mut text = String::new();
                heading_text(node, &mut text);
                let title = if text.trim().is_empty() {
                    "小节".into()
                } else {
                    text.chars().take(160).collect()
                };
                self.out.contents.push(Heading {
                    title,
                    level: level + self.depth,
                    target,
                });
                let h = (level + 1).min(6);
                self.out.html(&format!("<h{h}{anchor}>"));
                self.body(node, false)?;
                self.out.html(&format!("</h{h}>"));
                return Ok(());
            }
        }
        match k {
            "NodeText"
            | "NodeLinkText"
            | "NodeBackslashContent"
            | "NodeEmojiUnicode"
            | "NodeEmojiAlias"
            | "NodeCodeSpanContent"
            | "NodeBlockRefText"
            | "NodeFileAnnotationRefText" => self.out.html(&escape(data(node))),
            "NodeInlineHTML" => {}
            "NodeTextMark" => self.mark(node),
            "NodeHTMLEntity" => self.out.html(&escape(&decode_entities(data(node)))),
            "NodeBr" | "NodeHardBreak" | "NodeSoftBreak" => self.out.html("<br>"),
            "NodeThematicBreak" => self.out.html(&format!("<hr{anchor}>")),
            "NodeBlockRef" => {
                let text = child(node, "NodeBlockRefText");
                self.reference(
                    child(node, "NodeBlockRefID"),
                    if text.is_empty() {
                        child(node, "NodeBlockRefDynamicText")
                    } else {
                        text
                    },
                );
            }
            "NodeImage" => self.image(child(node, "NodeLinkDest"), child(node, "NodeLinkText"))?,
            "NodeLink" => self.link(child(node, "NodeLinkDest"), child(node, "NodeLinkText")),
            "NodeMathBlock" => {
                self.out.html(&format!("<div class=\"formula\"{anchor}>"));
                self.out.formula(child(node, "NodeMathBlockContent"), true);
                self.out.html("</div>");
            }
            "NodeInlineMath" => self
                .out
                .formula(child(node, "NodeInlineMathContent"), false),
            "NodeCodeBlock" | "NodeHTMLBlock" | "NodeYamlFrontMatter" => {
                let source = match k {
                    "NodeCodeBlock" => child(node, "NodeCodeBlockCode"),
                    "NodeYamlFrontMatter" => child(node, "NodeYamlFrontMatterContent"),
                    _ => data(node),
                };
                self.out.html(&format!(
                    "<pre{anchor}><code>{}</code></pre>",
                    escape(source)
                ));
            }
            "NodeTaskListItemMarker" => {
                let checked = node["TaskListItemChecked"] == true
                    || matches!(node["TaskListItemMarker"].as_u64(), Some(88 | 120))
                    || data(node).eq_ignore_ascii_case("[x]");
                self.out.html(if checked { "☑ " } else { "☐ " });
            }
            "NodeTableCell" => {
                let tag = if header { "th" } else { "td" };
                let mut attrs = String::new();
                for key in ["rowspan", "colspan"] {
                    if let Ok(value) = field(&node["Properties"], key).parse::<u16>()
                        && (2..=256).contains(&value)
                    {
                        attrs.push_str(&format!(" {key}=\"{value}\""))
                    }
                }
                let hidden = field(&node["Properties"], "class") == "fn__none";
                if hidden && children(node).is_empty() {
                    return Ok(());
                }
                self.out.html(&format!("<{tag}{attrs}>"));
                if let Some(raw) = crate::rich_table::source(node) {
                    if let Some(visible) = simple_cell(raw) {
                        self.out.html(&visible);
                    } else {
                        self.out.report.simplified += 1;
                        if children(node).is_empty() {
                            self.out
                                .html("<span class=\"omitted\">〔富文本单元格〕</span>");
                        } else {
                            self.body(node, false)?
                        }
                    }
                } else {
                    self.body(node, false)?
                }
                self.out.html(&format!("</{tag}>"));
            }
            "NodeWidget"
            | "NodeAttributeView"
            | "NodeIFrame"
            | "NodeAudio"
            | "NodeVideo"
            | "NodeCustomBlock"
            | "NodeBlockQueryEmbed" => {
                self.out.report.simplified += 1;
                self.out.html(&format!(
                    "<div class=\"omitted\"{anchor}>〔交互块未导出〕</div>"
                ));
            }
            "NodeKramdownSpanIAL"
            | "NodeKramdownBlockIAL"
            | "NodeLinkDest"
            | "NodeBlockRefID"
            | "NodeFileAnnotationRefID" => {}
            _ => {
                let tag = match k {
                    "NodeParagraph" => "p",
                    "NodeBlockquote" | "NodeCallout" => "blockquote",
                    "NodeList" if node["ListData"]["Typ"] == 1 => "ol",
                    "NodeList" => "ul",
                    "NodeListItem" => "li",
                    "NodeCodeSpan" => "code",
                    "NodeStrong" => "strong",
                    "NodeEmphasis" => "em",
                    "NodeStrikethrough" => "s",
                    "NodeTable" => "table",
                    "NodeTableHead" => "thead",
                    "NodeTableRow" => "tr",
                    _ if !anchor.is_empty() => "div",
                    _ => "",
                };
                if tag == "ol" {
                    let start = node["ListData"]["Start"]
                        .as_u64()
                        .or_else(|| {
                            children(node)
                                .first()?
                                .get("ListData")?
                                .get("Num")?
                                .as_u64()
                        })
                        .unwrap_or(1)
                        .min(999_999_999);
                    self.out.html(&format!("<ol{anchor} start=\"{start}\">"))
                } else if !tag.is_empty() {
                    self.out.html(&format!("<{tag}{anchor}>"))
                }
                self.body(node, header || k == "NodeTableHead")?;
                if !tag.is_empty() {
                    self.out.html(&format!("</{tag}>"))
                }
            }
        }
        Ok(())
    }
}
