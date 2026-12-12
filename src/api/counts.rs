//! Read-only counterparts of filesys/stat.go and Lute's Node.Stat.
//! BlockDOM is tokenized in memory, never rendered or loaded into a WebView.
use crate::{Error, Result};
use html5ever::tokenizer::{
    BufferQueue, StartTag, Tag, Token, TokenSink, TokenSinkResult, Tokenizer,
};
use rusqlite::{Connection, params};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
};

#[derive(Clone, Copy, Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct Stat {
    rune_count: usize,
    word_count: usize,
    link_count: usize,
    image_count: usize,
    ref_count: usize,
    block_count: usize,
    #[serde(skip)]
    first_ascii: Option<bool>,
    #[serde(skip)]
    last_ascii: bool,
    #[serde(skip)]
    embed: bool,
}

impl Stat {
    // Lute counts each non-ASCII scalar and each contiguous non-space ASCII
    // run as a word. Whitespace is a separator and contributes no runes.
    fn text(&mut self, text: &str) {
        for c in text.chars() {
            let space = c.is_whitespace();
            let ascii = !space && c.is_ascii();
            self.first_ascii.get_or_insert(ascii);
            if !space {
                self.rune_count += 1;
                self.word_count += usize::from(!ascii || !self.last_ascii);
            }
            self.last_ascii = ascii;
        }
    }

    fn add(&mut self, other: Self, n: usize) {
        self.rune_count += n * other.rune_count;
        self.word_count += n * other.word_count;
        self.link_count += n * other.link_count;
        self.image_count += n * other.image_count;
        self.ref_count += n * other.ref_count;
        self.block_count += n * other.block_count;
        self.embed |= other.embed;
    }

    fn append(&mut self, other: Self) {
        self.add(other, 1);
        if let Some(first) = other.first_ascii {
            // Inline fragments do not create word boundaries.
            if self.last_ascii && first {
                self.word_count -= 1;
            }
            self.first_ascii.get_or_insert(first);
            self.last_ascii = other.last_ascii;
        }
    }

    fn mark(&mut self, types: &str) {
        self.link_count += usize::from(types.split(' ').any(|s| s == "a"));
        self.ref_count += usize::from(
            types
                .split(' ')
                .any(|s| matches!(s, "block-ref" | "file-annotation-ref")),
        );
    }
}

fn is_block(kind: &str) -> bool {
    matches!(
        kind,
        "NodeDocument"
            | "NodeParagraph"
            | "NodeHeading"
            | "NodeThematicBreak"
            | "NodeBlockquote"
            | "NodeList"
            | "NodeListItem"
            | "NodeHTMLBlock"
            | "NodeCodeBlock"
            | "NodeTable"
            | "NodeMathBlock"
            | "NodeFootnotesDefBlock"
            | "NodeFootnotesDef"
            | "NodeToC"
            | "NodeYamlFrontMatter"
            | "NodeBlockQueryEmbed"
            | "NodeKramdownBlockIAL"
            | "NodeSuperBlock"
            | "NodeGitConflict"
            | "NodeAudio"
            | "NodeVideo"
            | "NodeIFrame"
            | "NodeWidget"
            | "NodeAttributeView"
            | "NodeCustomBlock"
            | "NodeCallout"
            | "NodeTabs"
            | "NodeTabItem"
            | "NodeMindmap"
            | "NodeMindmapItem"
    )
}

fn children(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}

fn visit<'a>(
    node: &'a Value,
    collect: &mut impl FnMut(&'a Value, Stat) -> Result<()>,
) -> Result<Stat> {
    let mut stat = Stat::default();
    let kind = node["Type"].as_str().unwrap_or_default();
    if is_block(kind) {
        stat.text(" ");
        stat.block_count = usize::from(kind != "NodeDocument");
        stat.embed = kind == "NodeBlockQueryEmbed";
    }
    match kind {
        "NodeText"
        | "NodeLinkText"
        | "NodeBlockRefText"
        | "NodeBlockRefDynamicText"
        | "NodeFileAnnotationRefText"
        | "NodeFootnotesRef"
        | "NodeCodeSpanContent"
        | "NodeCodeBlockCode"
        | "NodeInlineMathContent"
        | "NodeMathBlockContent"
        | "NodeHTMLEntity"
        | "NodeEmojiAlias"
        | "NodeEmojiUnicode"
        | "NodeBackslashContent"
        | "NodeYamlFrontMatterContent"
        | "NodeGitConflictContent" => stat.text(node["Data"].as_str().unwrap_or_default()),
        "NodeTextMark" => {
            // Stat uses the stored tokens, including escaped entities.
            if let Some(text) = node["TextMarkTextContent"]
                .as_str()
                .filter(|s| !s.is_empty())
            {
                stat.text(text);
            } else if let Some(text) = ["TextMarkInlineMathContent", "TextMarkInlineMemoContent"]
                .iter()
                .find_map(|key| node[key].as_str().filter(|s| !s.is_empty()))
            {
                stat.text(&text.replace("_esc_newline_", " "));
            }
            stat.mark(node["TextMarkType"].as_str().unwrap_or_default());
        }
        "NodeImage" => stat.image_count = 1,
        "NodeLink" => stat.link_count = 1,
        "NodeBlockRef" => stat.ref_count = 1,
        _ => (),
    }
    for child in children(&node["Children"]) {
        stat.append(visit(child, collect)?);
    }
    collect(node, stat)?;
    Ok(stat)
}

/// Template statBlock is deliberately restricted to a supplied document
/// tree. A database block would require accessing unrelated records.
pub(crate) fn document_stat(
    root: &Value,
) -> Result<std::collections::BTreeMap<&'static str, usize>> {
    let stat = visit(root, &mut |node, _| {
        if node["Type"] == "NodeAttributeView" {
            return Err(Error::Invalid("暂不支持统计含数据库块的模板来源文档"));
        }
        Ok(())
    })?;
    Ok(std::collections::BTreeMap::from([
        ("RuneCount", stat.rune_count),
        ("WordCount", stat.word_count),
        ("LinkCount", stat.link_count),
        ("ImageCount", stat.image_count),
        ("RefCount", stat.ref_count),
        ("BlockCount", stat.block_count),
    ]))
}

fn blocks(db: &Connection, ids: &Value) -> Result<Stat> {
    let array = ids
        .as_array()
        .ok_or(Error::Invalid("Field [ids] should be of type [Array]"))?;
    if array.len() > 500 {
        return Err(Error::Invalid("请求的块数量过多"));
    }
    let mut wanted = HashMap::<&str, usize>::new();
    for id in array {
        let id = id
            .as_str()
            .ok_or(Error::Invalid("Field [ids] should be an array of strings"))?;
        if super::valid(id) {
            *wanted.entry(id).or_default() += 1;
        }
    }
    // Resolve ambiguous IDs before reading any document. Parse each distinct
    // tree once, even when a caller asks for overlapping subtrees or repeats.
    let mut lookup = db.prepare_cached(
        "SELECT s.note FROM source_blocks s JOIN notes n ON n.id=s.note
        WHERE s.block=? AND n.trash=0 LIMIT 2",
    )?;
    let mut docs = HashMap::new();
    let duplicate = || Error::Invalid("存在重复块 ID");
    for &id in wanted.keys() {
        let mut rows = lookup.query([id])?;
        if let Some(row) = rows.next()? {
            docs.insert(row.get::<_, i64>(0)?, id);
            if rows.next()?.is_some() {
                return Err(duplicate());
            }
        }
    }
    let mut total = Stat::default();
    for id in docs.values() {
        let Some(doc) = super::load(db, id)? else {
            continue;
        };
        let mut seen = HashSet::new();
        visit(&doc.root, &mut |node, mut stat| {
            if let Some(key) = node["ID"].as_str()
                && let Some(&n) = wanted.get(key)
            {
                if !seen.insert(key) {
                    return Err(duplicate());
                }
                stat.block_count = 1;
                total.add(stat, n);
            }
            Ok(())
        })?;
    }
    Ok(total)
}

fn tree(db: &Connection, body: &Value) -> Result<Value> {
    let id = body
        .get("id")
        .ok_or(Error::Invalid("Field [id] is required"))?
        .as_str()
        .ok_or(Error::Invalid("Field [id] should be of type [String]"))?
        .trim();
    if !matches!(body["includeEmbed"], Value::Null | Value::Bool(_)) {
        return Err(Error::Invalid(
            "Field [includeEmbed] should be of type [Boolean]",
        ));
    }
    if id.is_empty() {
        return Err(Error::Invalid("Field [id] must not be empty"));
    }
    if !super::valid(id) {
        return Err(super::INVALID_ID);
    }
    let Some(doc) = super::load(db, id)? else {
        return Ok(json!({"reqId":body["reqId"],"stat":null}));
    };
    doc.find(id)?;
    let mut databases = HashMap::<&str, usize>::new();
    let mut stat = visit(&doc.root, &mut |node, _| {
        if node["Type"] == "NodeAttributeView"
            && let Some(key) = node["AttributeViewID"].as_str()
        {
            *databases.entry(key).or_default() += 1;
        }
        Ok(())
    })?;
    for (key, n) in databases {
        stat.add(database(db, id, key)?, n);
    }
    // Like a SiYuan reader, report the presence of embeds but never run them.
    Ok(json!({"reqId":body["reqId"],"stat":stat,"containsEmbed":stat.embed}))
}

pub(super) fn query(db: &Connection, path: &str, body: &Value) -> Result<Value> {
    let stat = match path {
        "/api/block/getContentWordCount" => {
            let source = body
                .get("content")
                .ok_or(Error::Invalid("Field [content] is required"))?
                .as_str()
                .ok_or(Error::Invalid("Field [content] should be of type [String]"))?;
            content(source)?
        }
        "/api/block/getBlocksWordCount" => blocks(
            db,
            body.get("ids")
                .ok_or(Error::Invalid("Field [ids] is required"))?,
        )?,
        "/api/block/getTreeStat" => return tree(db, body),
        _ => return Err(Error::Invalid("暂不支持此接口")),
    };
    Ok(json!({"reqId":body["reqId"],"stat":stat}))
}

fn database(db: &Connection, id: &str, key: &str) -> Result<Stat> {
    let mut stat = Stat::default();
    if key.is_empty() || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
        return Ok(stat);
    }
    let mut q = db.prepare_cached(
        "SELECT coalesce(r.edited,r.data) FROM source_blocks s JOIN notes n ON s.note=n.id
            JOIN books b ON b.id=n.book JOIN resources r ON r.workspace=b.workspace
            WHERE n.trash=0 AND s.block=?1 AND (r.path=?2 OR r.path=b.source_path||'/'||?2) LIMIT 2",
    )?;
    let mut rows = q.query(params![id, format!("storage/av/{key}.json")])?;
    let Some(row) = rows.next()? else {
        return Ok(stat);
    };
    let data: Vec<u8> = row.get(0)?;
    if rows.next()?.is_some() {
        return Err(Error::Invalid("存在重复数据库 ID"));
    }
    let Ok(doc) = serde_json::from_slice::<Value>(&data) else {
        return Ok(stat);
    };
    if doc["id"] != key {
        return Ok(stat);
    }
    // SiYuan concatenates AV cells without separators, then counts the
    // resulting BlockDOM. Links, images and refs come from typed cells only.
    let mut source = String::new();
    for field in children(&doc["keyValues"]) {
        let kind = field["key"]["type"].as_str().unwrap_or_default();
        for v in children(&field["values"]) {
            let cell = &v[kind];
            match kind {
                "block" | "url" | "text" | "email" | "phone" => {
                    if let Some(s) = cell["content"].as_str().filter(|s| !s.trim().is_empty()) {
                        stat.link_count += usize::from(kind == "url");
                        stat.ref_count += usize::from(kind == "block" && v["isDetached"] != true);
                        source.push_str(s);
                    }
                }
                "number" if cell["isNotEmpty"] == true => {
                    if cell["format"] == "percent" {
                        let percent = format!(
                            "{:.2}",
                            cell["content"].as_f64().unwrap_or_default() * 100.0
                        );
                        source.push_str(percent.trim_end_matches('0').trim_end_matches('.'));
                        source.push('%');
                    } else if let Some(s) =
                        cell["formattedContent"].as_str().filter(|s| !s.is_empty())
                    {
                        source.push_str(s);
                    } else if let Some(n) = cell["content"].as_f64() {
                        source.push_str(&n.to_string());
                    }
                }
                "location" => {
                    let name = cell["name"].as_str().unwrap_or_default().trim();
                    source.push_str(name);
                    if let (Some(lat), Some(lon)) =
                        (cell["latitude"].as_f64(), cell["longitude"].as_f64())
                    {
                        if !name.is_empty() {
                            source.push_str("; ");
                        }
                        source.push_str(&format!("{}, {} [WGS84]", lat + 0.0, lon + 0.0));
                    }
                }
                "mAsset" => {
                    stat.image_count += children(cell)
                        .iter()
                        .filter(|a| a["type"] == "image")
                        .count()
                }
                _ => (),
            }
        }
    }
    let parsed = content(&source)?;
    stat.rune_count = parsed.rune_count;
    stat.word_count = parsed.word_count;
    Ok(stat)
}

#[derive(Clone, Copy, Default)]
struct Frame {
    skip: bool,
    paragraph: bool,
    editable: bool,
    styled: bool,
    image: bool,
}

struct Element {
    frame: Frame,
    before: usize,
    types: String,
    href: Option<String>,
}

#[derive(Default)]
struct Dom {
    frames: Vec<Element>,
    stat: Stat,
    deep: bool,
    last_link: Option<String>,
}

fn attr<'a>(tag: &'a Tag, key: &str) -> &'a str {
    tag.attrs
        .iter()
        .find(|a| &*a.name.local == key)
        .map(|a| a.value.as_ref())
        .unwrap_or_default()
}
impl Dom {
    fn close(&mut self) {
        let Some(element) = self.frames.pop() else {
            return;
        };
        if self.stat.rune_count == element.before || element.frame.skip {
            return;
        }
        self.stat.mark(&element.types);
        if element.href.is_some() && element.href == self.last_link {
            self.stat.link_count -= 1;
        }
        self.last_link = element.href;
    }

    fn start(&mut self, tag: &Tag, mut frame: Frame) -> Frame {
        let name = tag.name.as_ref();
        let kind = attr(tag, "data-type");
        if frame.skip
            || matches!(name, "script" | "style" | "svg")
            || attr(tag, "spin") == "1"
            || attr(tag, "class").split_ascii_whitespace().any(|c| {
                matches!(
                    c,
                    "protyle-attr"
                        | "callout-info"
                        | "tab-item-info"
                        | "protyle-action"
                        | "protyle-custom"
                        | "__copy"
                        | "sb__resize"
                        | "protyle-linenumber__rows"
                        | "hljs"
                )
            })
        {
            frame.skip = true;
            return frame;
        }
        if is_block(kind) {
            self.stat.text(" ");
            self.last_link = None;
            frame.paragraph = kind == "NodeParagraph";
            match kind {
                "NodeCodeBlock" | "NodeMathBlock" => {
                    self.stat.text(attr(tag, "data-content"));
                    frame.skip = true;
                }
                "NodeHTMLBlock"
                | "NodeBlockQueryEmbed"
                | "NodeWidget"
                | "NodeAttributeView"
                | "NodeIFrame" => frame.skip = true,
                _ => (),
            }
        } else if attr(tag, "contenteditable") == "true" {
            frame.editable = true;
        } else {
            match name {
                "wbr" => self.stat.text("‸"),
                "br" if frame.paragraph => self.stat.text(" "),
                "img" if frame.image => {
                    self.stat.image_count += 1;
                    self.stat.text(attr(tag, "alt"));
                }
                "span" if kind == "img" => frame.image = true,
                "span" if kind == "inline-math" => {
                    self.stat
                        .text(&attr(tag, "data-content").replace("_esc_newline_", " "));
                    frame.skip = true;
                }
                "span" | "strong" | "em" | "code" | "s" | "kbd" | "u" | "mark" | "sub" | "sup" => {
                    frame.styled = true;
                }
                _ if !frame.editable => frame.skip = true,
                _ => (),
            }
        }
        frame
    }
}

#[derive(Default)]
struct Sink(RefCell<Dom>);
impl TokenSink for Sink {
    type Handle = ();
    fn process_token(&self, token: Token, _line: u64) -> TokenSinkResult<()> {
        let mut dom = self.0.borrow_mut();
        if dom.deep {
            return TokenSinkResult::Continue;
        }
        let frame = dom.frames.last().map(|el| el.frame).unwrap_or_default();
        match token {
            Token::TagToken(tag) => {
                let container = !matches!(
                    tag.name.as_ref(),
                    "area"
                        | "base"
                        | "br"
                        | "col"
                        | "embed"
                        | "hr"
                        | "img"
                        | "input"
                        | "link"
                        | "meta"
                        | "param"
                        | "source"
                        | "track"
                        | "wbr"
                );
                if tag.kind == StartTag {
                    let child = dom.start(&tag, frame);
                    if container && !tag.self_closing {
                        if dom.frames.len() >= 256 {
                            dom.deep = true;
                        } else {
                            let types = if child.styled && !child.skip {
                                attr(&tag, "data-type")
                            } else {
                                ""
                            };
                            let href = types
                                .split(' ')
                                .any(|s| s == "a")
                                .then(|| attr(&tag, "data-href").to_owned());
                            let before = dom.stat.rune_count;
                            dom.frames.push(Element {
                                frame: child,
                                before,
                                types: types.to_owned(),
                                href,
                            });
                        }
                    }
                } else if container {
                    dom.close();
                }
            }
            Token::EOFToken => {
                while !dom.frames.is_empty() {
                    dom.close();
                }
            }
            Token::CharacterTokens(text) if !frame.skip && !frame.image => {
                if !frame.styled {
                    dom.last_link = None;
                }
                if frame.styled && text.contains(['&', '<', '>']) {
                    dom.stat.text(
                        &text
                            .replace('&', "&amp;")
                            .replace('<', "&lt;")
                            .replace('>', "&gt;"),
                    );
                } else {
                    dom.stat.text(&text);
                }
            }
            _ => (),
        }
        TokenSinkResult::Continue
    }
}

fn content(source: &str) -> Result<Stat> {
    if source.len() > 8 * 1024 * 1024 {
        return Err(Error::Invalid("content is too large"));
    }
    if !source.contains(['<', '&']) {
        let mut stat = Stat::default();
        stat.text(source);
        return Ok(stat);
    }
    let q = BufferQueue::default();
    q.push_back(source.into());
    let parser = Tokenizer::new(Sink::default(), Default::default());
    let _ = parser.feed(&q);
    parser.end();
    let dom = parser.sink.0.into_inner();
    if dom.deep {
        return Err(Error::Invalid("content is too deeply nested"));
    }
    Ok(dom.stat)
}
