//! Administrator view of SiYuan bookmarks. Like QueryBookmarkBlocks, only
//! indexed blocks participate. Inline attributes are not block attributes.
use super::{
    Document, escape,
    order::{children, id, is_block},
    safe_link, snippet_style, valid,
};
use crate::{
    Error, Result,
    attributes::decode,
    siyuan::{decode_entities, encode_mark},
};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

const LARGE: Error = Error::Invalid("书签结果过大");
const UNSUPPORTED: Error =
    Error::Invalid("书签包含暂不支持的块或行内格式，请使用 getBookmarkLabels 查看标签");
const INVALID: Error = Error::Invalid("书签文档结构无效");
const MAX_BYTES: usize = 16 * 1024 * 1024;

fn field<'a>(node: &'a Value, key: &str) -> &'a str {
    node[key].as_str().unwrap_or_default()
}

pub(super) fn ial(raw: &str) -> String {
    encode_mark(&decode(raw))
        .replace('{', "&#123;")
        .replace('}', "&#125;")
}

// An outline heading owns following siblings down to the next heading
// of the same or a higher rank. Each nested container has a fresh stack.
pub(super) fn walk<'a>(
    node: &'a Value,
    parent: &'a str,
    visit: &mut impl FnMut(&'a Value, &'a str) -> Result<()>,
) -> Result<()> {
    if !is_block(node) || node["Type"] == "NodeKramdownBlockIAL" {
        return Ok(());
    }
    if valid(id(node)) {
        visit(node, parent)?;
    }
    if node["Type"] == "NodeCustomBlock" {
        return Ok(());
    }
    let mut headings: Vec<(u64, &str)> = Vec::new();
    for child in children(node) {
        let heading = child["Type"] == "NodeHeading";
        let level = child["HeadingLevel"].as_u64().unwrap_or(1);
        if heading {
            while headings.last().is_some_and(|(n, _)| *n >= level) {
                headings.pop();
            }
        }
        walk(
            child,
            headings.last().map_or(id(node), |&(_, key)| key),
            visit,
        )?;
        if heading {
            headings.push((level, id(child)));
        }
    }
    Ok(())
}

pub(super) fn scan(
    db: &Connection,
    mut visit: impl FnMut(&Document, &[(&Value, &str, &str)]) -> Result<()>,
) -> Result<()> {
    let mut docs = db.prepare_cached(
        r#"SELECT n.id,n.structure,n.title,coalesce(b.source_path,'local-'||b.id),n.parent
        FROM notes n JOIN books b ON b.id=n.book
        WHERE n.trash=0 AND n.structure IS NOT NULL AND
            (instr(n.structure,'"bookmark"') OR instr(n.structure,'\u'))"#,
    )?;
    let mut indexed = db.prepare_cached(
        "SELECT s.note FROM source_blocks s JOIN notes n ON s.note=n.id
        WHERE s.block=? AND n.trash=0 LIMIT 2",
    )?;
    let mut rows = docs.query([])?;
    let mut remaining = MAX_BYTES;
    while let Some(row) = rows.next()? {
        let note: i64 = row.get(0)?;
        let raw = row
            .get_ref(1)?
            .as_str()
            .map_err(|_| INVALID)?
            .trim_start_matches('\u{feff}');
        let doc = Document {
            root: serde_json::from_str(raw).map_err(|_| INVALID)?,
            title: row.get(2)?,
            book: row.get(3)?,
            book_name: String::new(),
            parent: row.get(4)?,
        };
        if doc.root["Type"] != "NodeDocument" || !valid(id(&doc.root)) {
            continue;
        }
        let mut hits = Vec::new();
        let mut seen = BTreeSet::new();
        walk(&doc.root, "", &mut |node, parent| {
            let Some(label) = node["Properties"]["bookmark"].as_str() else {
                return Ok(());
            };
            let mut owners = indexed.query([id(node)])?;
            let Some(owner) = owners.next()? else {
                return Ok(());
            };
            let owner: i64 = owner.get(0)?;
            if owners.next()?.is_some() || !seen.insert(id(node)) {
                return Err(Error::Invalid("存在重复块 ID"));
            }
            if owner == note {
                remaining = remaining.checked_sub(256 + label.len()).ok_or(LARGE)?;
                hits.push((node, parent, label));
            }
            Ok(())
        })?;
        if !hits.is_empty() {
            visit(&doc, &hits)?;
        }
    }
    Ok(())
}

pub(super) fn labels(db: &Connection, _body: &Value) -> Result<Value> {
    let mut names = BTreeSet::new();
    let mut remaining = MAX_BYTES;
    scan(db, |_, hits| {
        for &(_, _, raw) in hits {
            if !raw.is_empty() {
                let name = ial(raw).replace('\n', "_esc_newline_");
                if !names.contains(&name) {
                    remaining = remaining.checked_sub(name.len() + 3).ok_or(LARGE)?;
                    names.insert(name);
                }
            }
        }
        Ok(())
    })?;
    Ok(Value::Array(names.into_iter().map(Value::String).collect()))
}

#[derive(Default)]
struct Render {
    content: String,
    markdown: String,
    tag: String,
    fcontent: String,
    subtype: String,
    sort: i64,
}

impl Render {
    fn push_tag(&mut self, label: &str) -> Result<()> {
        if !self.tag.is_empty() {
            self.tag.push(' ');
        }
        self.tag.push('#');
        self.tag.push_str(&escape(label));
        self.tag.push('#');
        if self.tag.len() > MAX_BYTES {
            return Err(LARGE);
        }
        Ok(())
    }

    fn mark(&mut self, node: &Value) -> Result<()> {
        let kinds = field(node, "TextMarkType");
        let text = field(node, "TextMarkTextContent");
        let decoded = decode_entities(text);
        let mut attr = String::new();
        let mut md = text.to_owned();
        let mut boundary = false;
        // Never put raw imported markup or arbitrary attribute names into the DOM.
        if kinds.is_empty()
            || kinds.len() > 80
            || node
                .get("Properties")
                .is_some_and(|v| v.as_object().is_some_and(|m| !m.is_empty()))
        {
            return Err(UNSUPPORTED);
        }
        let mut seen = BTreeSet::new();
        for kind in kinds.split(' ') {
            if !seen.insert(kind) {
                return Err(UNSUPPORTED);
            }
            let delimiter = match kind {
                "strong" => "**",
                "em" => "*",
                "s" => "~~",
                "mark" => "==",
                "tag" => "#",
                "u" | "kbd" | "sub" | "sup" => {
                    boundary |= kind != "u";
                    md = format!("<{kind}>{md}</{kind}>");
                    continue;
                }
                "text" => {
                    md = format!(r#"<span data-type="text">{md}</span>"#);
                    continue;
                }
                "code" if kinds == kind && !decoded.contains('`') => {
                    boundary = true;
                    md = format!("`{decoded}`");
                    continue;
                }
                "a" if kinds == kind => {
                    let url = decode_entities(field(node, "TextMarkAHref"));
                    if !safe_link(&url) {
                        // Keep the readable label without an active destination.
                        continue;
                    }
                    let title = decode_entities(field(node, "TextMarkATitle"));
                    attr = format!(r#" data-href="{}""#, encode_mark(&url));
                    let suffix = if title.is_empty() {
                        String::new()
                    } else {
                        attr.push_str(&format!(r#" data-title="{}""#, encode_mark(&title)));
                        format!(r#" "{title}""#)
                    };
                    md = format!("[{decoded}]({url}{suffix})");
                    continue;
                }
                "block-ref" if kinds == kind => {
                    let target = field(node, "TextMarkBlockRefID");
                    let subtype = field(node, "TextMarkBlockRefSubtype");
                    if !valid(target) || !matches!(subtype, "s" | "d") {
                        return Err(UNSUPPORTED);
                    }
                    let q = if subtype == "d" { '\'' } else { '"' };
                    attr = format!(r#" data-subtype="{subtype}" data-id="{target}""#);
                    md = format!("(({target} {q}{text}{q}))");
                    continue;
                }
                "inline-math" if kinds == kind => {
                    let formula = field(node, "TextMarkInlineMathContent");
                    attr = format!(
                        r#" data-subtype="math" data-content="{}" contenteditable="false" class="render-node""#,
                        encode_mark(&decode_entities(formula))
                    );
                    md = format!("${formula}$");
                    continue;
                }
                "inline-memo" if kinds == kind => {
                    let memo = field(node, "TextMarkInlineMemoContent");
                    attr = format!(
                        r#" data-inline-memo-content="{}""#,
                        encode_mark(&decode_entities(memo))
                    );
                    md = format!("{text}<sup>({memo})</sup>");
                    continue;
                }
                _ => return Err(UNSUPPORTED),
            };
            if kind == "tag" {
                boundary = true;
                self.push_tag(&decoded)?;
            }
            md = format!("{delimiter}{md}{delimiter}");
        }
        if boundary {
            self.content.push('\u{200b}');
        }
        self.content
            .push_str(&format!(r#"<span data-type="{kinds}"{attr}>"#));
        if boundary {
            self.content.push('\u{2060}');
        }
        self.content.push_str(&encode_mark(&decoded));
        self.content.push_str("</span>");
        if boundary {
            self.content.push('\u{200b}');
        }
        self.markdown.push_str(&md);
        Ok(())
    }

    // Provide first-leaf search text only where it can be reconstructed
    // exactly. Formatted/nested lists need additional native indexing rules.
    fn container(doc: &Document, node: &Value) -> Result<Self> {
        let quote = node["Type"] == "NodeBlockquote";
        let list = node["Type"] == "NodeList";
        if !quote && node["ListData"]["Typ"].as_u64().unwrap_or(0) != 0 {
            return Err(UNSUPPORTED);
        }
        let mut result = Self {
            sort: 20,
            ..Default::default()
        };
        if !quote {
            result.subtype = "u".into();
        }
        let mut lines = Vec::new();
        for child in children(node) {
            if quote && child["Type"] == "NodeBlockquoteMarker" {
                continue;
            }
            let paragraph = if list {
                if child["Type"] != "NodeListItem" || children(child).len() != 1 {
                    return Err(UNSUPPORTED);
                }
                &children(child)[0]
            } else {
                child
            };
            if paragraph["Type"] != "NodeParagraph"
                || children(paragraph)
                    .iter()
                    .any(|n| n["Type"] != "NodeText" || field(n, "Data").contains('\n'))
            {
                return Err(UNSUPPORTED);
            }
            let p = Self::new(doc, paragraph)?;
            if lines.is_empty() {
                result.fcontent = escape(&p.markdown);
            }
            result.content.push_str(&p.content);
            if result.content.len() > MAX_BYTES {
                return Err(LARGE);
            }
            lines.push(p.markdown);
        }
        if lines.is_empty() || (!quote && !list && lines.len() != 1) {
            return Err(UNSUPPORTED);
        }
        result.markdown = if quote {
            format!("> {}", lines.join("\n>\n> "))
        } else {
            format!("- {}", lines.join("\n- "))
        };
        result.limit_markdown();
        Ok(result)
    }

    fn limit_markdown(&mut self) {
        if let Some((i, _)) = self.markdown.char_indices().nth(5120) {
            self.markdown.truncate(i);
            self.markdown.push_str("...");
        }
    }

    fn new(doc: &Document, node: &Value) -> Result<Self> {
        let mut render = Self::default();
        match field(node, "Type") {
            "NodeDocument" => {
                render.content = doc.title.clone();
                render.fcontent = escape(&normalize(&doc.title));
                for tag in decode(field(&node["Properties"], "tags"))
                    .split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    render.push_tag(tag)?;
                }
                return Ok(render);
            }
            "NodeParagraph" => render.sort = 10,
            "NodeBlockquote" | "NodeList" | "NodeListItem" => return Self::container(doc, node),
            "NodeHeading" => {
                let level = node["HeadingLevel"]
                    .as_u64()
                    .filter(|l| (1..=6).contains(l))
                    .ok_or(UNSUPPORTED)?;
                render.sort = 5;
                render.subtype = format!("h{level}");
                render.markdown = format!("{} ", "#".repeat(level as usize));
            }
            "NodeThematicBreak" => {
                render.sort = 100;
                render.markdown = "---".into();
                return Ok(render);
            }
            _ => return Err(UNSUPPORTED),
        }
        for child in children(node) {
            match field(child, "Type") {
                "NodeText" => {
                    let data = field(child, "Data");
                    render
                        .content
                        .push_str(&encode_mark(data).replace(' ', "&nbsp;"));
                    render.markdown.push_str(data);
                }
                "NodeTextMark" => render.mark(child)?,
                "NodeKramdownSpanIAL" => (),
                _ => return Err(UNSUPPORTED),
            }
            if render.content.len() + render.markdown.len() > MAX_BYTES {
                return Err(LARGE);
            }
        }
        if node["Type"] == "NodeHeading"
            && let Some(style) = snippet_style(node)
        {
            let style = escape(&style);
            render.content = format!(r#"<span style="{style}">{}</span>"#, render.content);
        }
        render.content = render.content.trim().replace('\n', "");
        render.markdown = normalize(render.markdown.trim());
        render.limit_markdown();
        Ok(render)
    }
}

pub(super) fn normalize(s: &str) -> String {
    s.replace('\u{200b}', "").replace("\u{200d}#", "#")
}

fn block(doc: &Document, node: &Value, parent: &str, path: &str, hpath: &str) -> Result<Value> {
    let attrs = &node["Properties"];
    let attr = |key| escape(&decode(field(attrs, key)));
    let name = attr("name");
    let render = Render::new(doc, node)?;
    let content = if name.is_empty() {
        render.content
    } else {
        escape(&name)
    };
    let mut fields = super::properties(node);
    for value in fields.as_object_mut().ok_or(INVALID)?.values_mut() {
        *value = Value::String(ial(value.as_str().ok_or(INVALID)?));
    }
    Ok(json!({
        "box":doc.book,"path":path,"hPath":hpath,"id":id(node),"rootID":id(&doc.root),"parentID":parent,
        "name":name,"alias":attr("alias"),"memo":attr("memo"),"tag":render.tag,"content":content,"fcontent":render.fcontent,
        "markdown":render.markdown,"folded":false,"type":node["Type"],"subType":render.subtype,
        "refText":"","refs":null,"defID":"","defPath":"","ial":fields,"children":null,"depth":1,
        "count":0,"refCount":0,"sort":render.sort,"created":&id(node)[..14],"updated":field(attrs,"updated"),
        "riffCardID":"","riffCard":null
    }))
}

pub(super) fn get(db: &Connection, _body: &Value) -> Result<Value> {
    let mut groups = BTreeMap::<String, Vec<Value>>::new();
    let mut remaining = MAX_BYTES;
    scan(db, |doc, hits| {
        let path = doc.path(db, false)?;
        let hpath = escape(&doc.path(db, true)?);
        for &(node, parent, raw) in hits {
            let item = block(doc, node, parent, &path, &hpath)?;
            let size = serde_json::to_vec(&item).map_err(|_| INVALID)?.len();
            remaining = remaining.checked_sub(size + raw.len() + 80).ok_or(LARGE)?;
            groups.entry(decode(raw)).or_default().push(item);
        }
        Ok(())
    })?;
    Ok(Value::Array(
        groups
            .into_iter()
            .map(|(name, mut items)| {
                items.sort_unstable_by(|a, b| field(a, "id").cmp(field(b, "id")));
                let mut group =
                    json!({"name":name,"type":"bookmark","count":items.len(),"depth":0});
                group["blocks"] = Value::Array(items);
                group
            })
            .collect(),
    ))
}
