use crate::{Draft, Error, Result, Store, blocks, siyuan};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag};
use serde::Deserialize;
use serde_json::{Value, json};
use std::borrow::Cow;

#[derive(Deserialize, Debug)]
pub struct TextFile {
    pub name: String,
    pub content: String,
}

impl Store {
    /// Keep the exact source as revision 1, including BOM and original line
    /// endings. Revision 2 is native, so exports never mistake this for a .sy.
    pub fn import_text(&self, book: i64, files: Vec<TextFile>) -> Result<Vec<i64>> {
        if files.is_empty()
            || files.len() > 500
            || files.iter().map(|file| file.content.len()).sum::<usize>() > 32 * 1024 * 1024
        {
            return Err(Error::Invalid(
                "每批可导入 1 至 500 个文本文件，总计不超过 32 MiB",
            ));
        }
        let tx = self.0.unchecked_transaction()?;
        let mut ids = Vec::new();
        let now = blocks::stamp(&tx)?;
        for TextFile { name, content } in files {
            let (title, extension) = name
                .rsplit_once('.')
                .ok_or(Error::Invalid("请使用 .md、.markdown 或 .txt 文件"))?;
            if title.trim().is_empty()
                || name.contains(['/', '\\'])
                || name.chars().any(char::is_control)
            {
                return Err(Error::Invalid("无效的文件名"));
            }
            let original = Draft {
                title: title.to_owned(),
                body: content,
            };
            crate::check(&original)?;
            let normalized = original
                .body
                .strip_prefix('\u{feff}')
                .unwrap_or(&original.body)
                .replace("\r\n", "\n")
                .replace('\r', "\n");
            let mut builder = Builder {
                db: &tx,
                now: &now,
                count: 0,
                ids: std::collections::HashSet::new(),
                remaining: 32 * 1024 * 1024,
            };
            let mut nodes = match extension.to_ascii_lowercase().as_str() {
                "md" | "markdown" => {
                    let markdown = Markdown::new(&normalized);
                    builder.parse(&mut markdown.events(), 0, &Format::default())?
                }
                "txt" => normalized
                    .split("\n\n")
                    .map(|part| builder.paragraph(part))
                    .collect::<Result<Vec<_>>>()?,
                _ => return Err(Error::Invalid("请使用 .md、.markdown 或 .txt 文件")),
            };
            if nodes.is_empty() {
                nodes.push(builder.paragraph("")?)
            }
            let mut root = builder.block("NodeDocument", nodes)?;
            root["Properties"]["type"] = json!("doc");
            root["Spec"] = json!("2");
            siyuan::write_title(&mut root, title)?;
            let raw = root.to_string();
            if raw.len() > 32 * 1024 * 1024 {
                return Err(too_large());
            }
            let (_, draft) = siyuan::parse(&raw)?;
            let id = self.create(book, original)?;
            self.write_revision(id, 1, draft, Some(raw))?;
            ids.push(id);
        }
        tx.commit()?;
        Ok(ids)
    }
}

/// Apply trusted parser behavior to rendered Markdown inside the caller's
/// transaction. Preserve the identity and properties used by template fields.
pub(crate) fn set_markdown(
    db: &rusqlite::Connection,
    root: &mut Value,
    now: &str,
    body: &str,
) -> Result<()> {
    let normalized = body.replace("\r\n", "\n").replace('\r', "\n");
    let mut builder = Builder {
        db,
        now,
        count: 0,
        ids: std::collections::HashSet::from([root["ID"]
            .as_str()
            .ok_or(Error::Invalid("缺少日记文档 ID"))?
            .to_owned()]),
        remaining: 32 * 1024 * 1024,
    };
    let markdown = Markdown::new(&normalized);
    let mut nodes = builder.parse(&mut markdown.events(), 0, &Format::default())?;
    if nodes.is_empty() {
        nodes.push(builder.paragraph("")?);
    }
    root["Children"] = Value::Array(nodes);
    Ok(())
}

const OPTIONS: Options = Options::ENABLE_STRIKETHROUGH
    .union(Options::ENABLE_TASKLISTS)
    .union(Options::ENABLE_TABLES)
    .union(Options::ENABLE_MATH);

// pulldown-cmark treats display math as an inline span, so list markers,
// empty lines or a leading '>' in an equation can split it into unrelated
// blocks. Shield standalone display fences first. Remember offsets instead
// of a magic token that could collide with user input.
pub(crate) struct Markdown<'a> {
    text: Cow<'a, str>,
    display: Vec<(usize, &'a str)>,
}

impl<'a> Markdown<'a> {
    pub(crate) fn new(text: &'a str) -> Self {
        let mut ret = Self {
            text: Cow::Borrowed(text),
            display: Vec::new(),
        };
        if !text.contains("$$") {
            return ret;
        }
        let mut output = String::new();
        let mut offset = 0;
        let mut protected = Parser::new_ext(text, OPTIONS.difference(Options::ENABLE_MATH))
            .into_offset_iter()
            .filter_map(|(event, range)| match event {
                Event::Start(Tag::CodeBlock(_) | Tag::HtmlBlock)
                | Event::Code(_)
                | Event::InlineHtml(_) => Some(range),
                _ => None,
            })
            .peekable();
        let mut opening = None;
        let mut pos = 0;
        for raw in text.split_inclusive('\n') {
            let start = pos;
            pos += raw.len();
            let line = raw.trim_start_matches(' ');
            let indent = raw.len() - line.len();
            let line = line.trim_end();
            if indent > 3 || !line.starts_with("$$") {
                continue;
            }
            while protected.peek().is_some_and(|r| r.end <= start) {
                protected.next();
            }
            if protected
                .peek()
                .is_some_and(|r| r.contains(&(start + indent)))
            {
                // Unclosed delimiters cannot steal a closing fence from
                // a later code example.
                opening = None;
                continue;
            }
            let (start, source) = if let Some((open, body_start)) = opening {
                if line != "$$" {
                    continue;
                }
                opening = None;
                let body = &text[body_start..start];
                (open, body.strip_suffix('\n').unwrap_or(body))
            } else if line == "$$" {
                opening = Some((start, pos));
                continue;
            } else if line.len() > 4
                && line.ends_with("$$")
                && !line[2..line.len() - 2].contains("$$")
            {
                (start, &line[2..line.len() - 2])
            } else {
                continue;
            };
            output.push_str(&text[offset..start]);
            output.push_str("\n\n");
            ret.display.push((output.len(), source));
            output.push_str("$$x$$\n\n");
            offset = pos;
        }
        if offset > 0 {
            output.push_str(&text[offset..]);
            ret.text = Cow::Owned(output);
        }
        ret
    }

    pub(crate) fn events(&self) -> impl Iterator<Item = Event<'_>> {
        self.with_options(OPTIONS)
    }
    fn with_options(&self, options: Options) -> impl Iterator<Item = Event<'_>> {
        let text = self.text.as_ref();
        let mut paragraph = None;
        let events =
            Parser::new_ext(text, options)
                .into_offset_iter()
                .map(move |(event, range)| {
                    match event {
                        Event::Start(Tag::Paragraph) => paragraph = Some(range),
                        Event::End(_) => paragraph = None,
                        Event::InlineMath(ref s)
                            if s.contains('\n')
                                || s.as_bytes().first().is_some_and(u8::is_ascii_digit)
                                    && text
                                        .as_bytes()
                                        .get(range.end)
                                        .is_some_and(u8::is_ascii_digit) =>
                        {
                            // Currency ranges, e.g. $5-$10 or $5到$10.
                            return Event::Text(text[range].into());
                        }
                        Event::DisplayMath(s) => {
                            if let Ok(index) =
                                self.display.binary_search_by_key(&range.start, |v| v.0)
                            {
                                return Event::DisplayMath(self.display[index].1.into());
                            }
                            // Quoted equations can be handled directly by the
                            // parser, which strips their container prefixes.
                            if paragraph.as_ref().is_some_and(|p| {
                                text[p.clone()].trim() == text[range.clone()].trim()
                            }) {
                                let body = s.strip_prefix('\n').unwrap_or(&s);
                                return Event::DisplayMath(
                                    body.strip_suffix('\n').unwrap_or(body).to_owned().into(),
                                );
                            }
                            return Event::Text(text[range].into());
                        }
                        _ => {}
                    }
                    event
                });
        // Entity decoding and escaped punctuation can fragment one mark.
        // Merge its text before formatting to avoid adjacent bold delimiters.
        pulldown_cmark::TextMergeStream::new(events)
    }
}

fn too_large() -> Error {
    Error::Invalid("文本结构过大或嵌套过深，请拆分文件后重试")
}

#[derive(Default, Clone)]
struct Format<'a> {
    marks: Vec<&'static str>,
    link: Option<(&'a str, &'a str)>,
}
impl Format<'_> {
    fn text(&self, text: &str) -> Value {
        if self.marks.is_empty() && self.link.is_none() {
            return json!({"Type":"NodeText","Data":text});
        }
        let mut node = json!({"Type":"NodeTextMark"});
        let field = if self.marks.contains(&"inline-math") {
            "TextMarkInlineMathContent"
        } else {
            "TextMarkTextContent"
        };
        node[field] = json!(siyuan::encode_mark(text));
        let mut marks = self.marks.clone();
        if let Some((url, title)) = self.link {
            if let Some(target) = url.strip_prefix("siyuan://blocks/").filter(|s| {
                !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            }) {
                marks.push("block-ref");
                node["TextMarkBlockRefID"] = json!(target);
                node["TextMarkBlockRefSubtype"] = json!("s");
            } else {
                marks.push("a");
                node["TextMarkAHref"] = json!(url);
                if !title.is_empty() {
                    node["TextMarkATitle"] = json!(title)
                }
            }
        }
        node["TextMarkType"] = json!(marks.join(" "));
        node
    }
}

struct Builder<'a> {
    db: &'a rusqlite::Connection,
    now: &'a str,
    count: usize,
    ids: std::collections::HashSet<String>,
    remaining: usize,
}

impl Builder<'_> {
    fn charge(&mut self) -> Result<()> {
        self.count += 1;
        if self.count > 100_000 {
            return Err(too_large());
        }
        Ok(())
    }

    fn block(&mut self, kind: &str, children: Vec<Value>) -> Result<Value> {
        self.charge()?;
        let id = loop {
            let candidate = blocks::new_id(self.db, self.now)?;
            if self.ids.insert(candidate.clone())
                && !self
                    .db
                    .prepare_cached("SELECT 1 FROM source_blocks WHERE block=?")?
                    .exists([&candidate])?
            {
                break candidate;
            }
        };
        let mut node = json!({"Type":kind,"ID":id,"Properties":{"id":id,"updated":self.now}});
        if !children.is_empty() {
            node["Children"] = Value::Array(children)
        }
        Ok(node)
    }

    fn paragraph(&mut self, text: &str) -> Result<Value> {
        self.block("NodeParagraph", vec![Format::default().text(text)])
    }

    fn code(&mut self, language: &str, text: String) -> Result<Value> {
        let length = text
            .as_bytes()
            .split(|c| *c != b'`')
            .map(<[u8]>::len)
            .max()
            .unwrap_or_default()
            .saturating_add(1)
            .max(3);
        if length > 4096 || language.len() > 4096 {
            return Err(too_large());
        }
        let fence = "`".repeat(length);
        let encoded = STANDARD.encode(&fence);
        let info = STANDARD.encode(language);
        let mut code = self.block("NodeCodeBlockCode", vec![])?;
        code["Data"] = Value::String(text);
        let mut node=self.block("NodeCodeBlock",vec![
            json!({"Type":"NodeCodeBlockFenceOpenMarker","Data":fence,"CodeBlockFenceLen":length}),
            json!({"Type":"NodeCodeBlockFenceInfoMarker","CodeBlockInfo":info}),
            code,
            json!({"Type":"NodeCodeBlockFenceCloseMarker","Data":fence,"CodeBlockFenceLen":length}),
        ])?;
        node["IsFencedCodeBlock"] = json!(true);
        node["CodeBlockFenceChar"] = json!(96);
        node["CodeBlockFenceLen"] = json!(length);
        node["CodeBlockOpenFence"] = json!(encoded);
        node["CodeBlockCloseFence"] = json!(encoded);
        node["CodeBlockInfo"] = json!(info);
        Ok(node)
    }

    // Tight CommonMark lists omit paragraph events. SiYuan always expects
    // standalone paragraphs inside items, with their own stable IDs.
    fn item(&mut self, children: Vec<Value>) -> Result<Value> {
        let mut body = Vec::new();
        let mut inline = Vec::new();
        for mut child in children {
            // Loose lists put the checkbox inside the first paragraph.
            if body.is_empty()
                && child["Type"] == "NodeParagraph"
                && child["Children"][0]["Type"] == "NodeTaskListItemMarker"
            {
                let fields = child["Children"].as_array_mut().ok_or_else(too_large)?;
                body.push(fields.remove(0));
            }
            if child["ID"].is_string() || child["Type"] == "NodeTaskListItemMarker" {
                if !inline.is_empty() {
                    body.push(self.block("NodeParagraph", std::mem::take(&mut inline))?)
                }
                body.push(child)
            } else {
                inline.push(child)
            }
        }
        if !inline.is_empty() {
            body.push(self.block("NodeParagraph", inline)?)
        }
        if body.is_empty() {
            body.push(self.paragraph("")?)
        }
        self.block("NodeListItem", body)
    }
}

fn list_data(start: Option<u64>, checked: Option<bool>) -> Value {
    if let Some(num) = start {
        json!({"Typ":1,"Num":num,"Delimiter":46,"Marker":STANDARD.encode(format!("{num}."))})
    } else if let Some(done) = checked {
        json!({"Typ":3,"BulletChar":45,"Checked":done,"Marker":"LQ=="})
    } else {
        json!({"BulletChar":45,"Marker":"LQ=="})
    }
}

impl Builder<'_> {
    fn parse<'md>(
        &mut self,
        events: &mut impl Iterator<Item = Event<'md>>,
        depth: usize,
        format: &Format<'_>,
    ) -> Result<Vec<Value>> {
        if depth > 40 {
            return Err(too_large());
        }
        let mut nodes = Vec::new();
        while let Some(event) = events.next() {
            self.charge()?;
            let node = match event {
                Event::Start(tag) => {
                    let mut style = format.clone();
                    match &tag {
                        Tag::Emphasis => style.marks.push("em"),
                        Tag::Strong => style.marks.push("strong"),
                        Tag::Strikethrough => style.marks.push("s"),
                        Tag::Link {
                            dest_url, title, ..
                        } => style.link = Some((dest_url, title)),
                        _ => (),
                    }
                    let mut body = self.parse(events, depth + 1, &style)?;
                    match tag {
                        Tag::Paragraph if body.len() == 1 && body[0]["Type"] == "NodeMathBlock" => {
                            body.remove(0)
                        }
                        Tag::Paragraph => self.block("NodeParagraph", body)?,
                        Tag::Heading { level, .. } => {
                            let mut heading = self.block("NodeHeading", body)?;
                            heading["HeadingLevel"] = json!(level as u8);
                            heading
                        }
                        Tag::CodeBlock(code) => {
                            let info = match &code {
                                CodeBlockKind::Fenced(language) => language.as_ref(),
                                _ => "",
                            };
                            self.code(info, plain(&body))?
                        }
                        Tag::HtmlBlock => self.paragraph(&plain(&body))?,
                        Tag::BlockQuote(_) => {
                            body.insert(0, json!({"Type":"NodeBlockquoteMarker","Data":">"}));
                            self.block("NodeBlockquote", body)?
                        }
                        Tag::List(start) => {
                            let mut task = false;
                            for (i, item) in body.iter_mut().enumerate() {
                                let checked = item["Children"][0]["TaskListItemChecked"].as_bool();
                                task |= checked.is_some();
                                item["ListData"] = list_data(start.map(|n| n + i as u64), checked);
                            }
                            let mut list = self.block("NodeList", body)?;
                            list["ListData"] = list_data(start, task.then_some(false));
                            list
                        }
                        Tag::Item => self.item(body)?,
                        Tag::Table(alignments) => {
                            // Lute reads the table vector and the attributes
                            // on individual cells in different renderers.
                            let aligns: Vec<u8> =
                                alignments.into_iter().map(|align| align as u8).collect();
                            for row in &mut body {
                                let row = if row["Type"] == "NodeTableHead" {
                                    &mut row["Children"][0]
                                } else {
                                    row
                                };
                                if let Some(cells) = row["Children"].as_array_mut() {
                                    for (cell, &align) in cells.iter_mut().zip(&aligns) {
                                        if align != 0 {
                                            cell["TableCellAlign"] = json!(align);
                                        }
                                    }
                                }
                            }
                            let mut table = self.block("NodeTable", body)?;
                            table["TableAligns"] = json!(aligns);
                            table
                        }
                        Tag::TableHead => {
                            for cell in &mut body {
                                cell["Data"] = json!("th")
                            }
                            json!({"Type":"NodeTableHead","Data":"thead","Children":[{"Type":"NodeTableRow","Data":"tr","Children":body}]})
                        }
                        Tag::TableRow => json!({"Type":"NodeTableRow","Data":"tr","Children":body}),
                        Tag::TableCell => {
                            json!({"Type":"NodeTableCell","Data":"td","Children":body})
                        }
                        Tag::Image {
                            dest_url, title, ..
                        } => {
                            let mut parts = vec![
                                json!({"Type":"NodeBang"}),
                                json!({"Type":"NodeOpenBracket"}),
                                json!({"Type":"NodeLinkText","Data":plain(&body)}),
                                json!({"Type":"NodeCloseBracket"}),
                                json!({"Type":"NodeOpenParen"}),
                                json!({"Type":"NodeLinkDest","Data":dest_url.as_ref()}),
                            ];
                            if !title.is_empty() {
                                parts.push(json!({"Type":"NodeLinkSpace","Data":" "}));
                                parts.push(json!({"Type":"NodeLinkTitle","Data":title.as_ref()}));
                            }
                            parts.push(json!({"Type":"NodeCloseParen"}));
                            json!({"Type":"NodeImage","Data":"span","Children":parts})
                        }
                        _ => {
                            nodes.extend(body);
                            continue;
                        }
                    }
                }
                Event::End(_) => break,
                Event::Text(text) | Event::Html(text) | Event::InlineHtml(text) => {
                    format.text(&text)
                }
                Event::InlineMath(text) => {
                    let mut style = format.clone();
                    style.marks.push("inline-math");
                    style.text(&text)
                }
                Event::DisplayMath(text) => self.block(
                    "NodeMathBlock",
                    vec![
                        json!({"Type":"NodeMathBlockOpenMarker"}),
                        json!({"Type":"NodeMathBlockContent","Data":text.as_ref()}),
                        json!({"Type":"NodeMathBlockCloseMarker"}),
                    ],
                )?,
                Event::Code(text) => {
                    let mut style = format.clone();
                    style.marks.push("code");
                    style.text(&text)
                }
                Event::Rule => self.block("NodeThematicBreak", vec![])?,
                Event::HardBreak => json!({"Type":"NodeHardBreak"}),
                Event::SoftBreak => json!({"Type":"NodeSoftBreak"}),
                Event::TaskListMarker(done) => {
                    json!({"Type":"NodeTaskListItemMarker","TaskListItemChecked":done,"Data":if done{"[X]"}else{"[ ]"}})
                }
                _ => return Err(Error::Invalid("暂不支持此 Markdown 元素")),
            };
            // A single reference definition may expand to many links.
            let bytes = |field: &str| node[field].as_str().map_or(0, str::len);
            let mut extra =
                bytes("TextMarkAHref") + bytes("TextMarkATitle") + bytes("TextMarkBlockRefID");
            if node["Type"] == "NodeImage" {
                extra += node["Children"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|c| c["Data"].as_str())
                    .map(str::len)
                    .sum::<usize>();
            }
            self.remaining = self.remaining.checked_sub(extra).ok_or_else(too_large)?;
            nodes.push(node);
        }
        Ok(nodes)
    }
}

fn plain(nodes: &[Value]) -> String {
    let mut text = String::new();
    for node in nodes {
        if let Some(raw) = node["Data"].as_str() {
            text.push_str(raw);
        } else if let Some(mark) = node["TextMarkTextContent"].as_str() {
            text.push_str(&siyuan::decode_entities(mark));
        } else if let Some(math) = node["TextMarkInlineMathContent"].as_str() {
            text.push('$');
            text.push_str(&siyuan::decode_entities(math));
            text.push('$');
        }
    }
    text
}

// Directory imports resolve wiki references after all IDs are known. Keep this
// option local so inline paste, templates and single-file imports stay unchanged.
#[cfg(target_os = "linux")]
pub(crate) fn tree(
    db: &rusqlite::Connection,
    title: &str,
    body: &str,
    wiki: bool,
) -> Result<Value> {
    let now = blocks::stamp(db)?;
    let normalized = body
        .trim_start_matches('\u{feff}')
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let mut builder = Builder {
        db,
        now: &now,
        count: 0,
        ids: Default::default(),
        remaining: 32 << 20,
    };
    let md = Markdown::new(&normalized);
    let options = if wiki {
        OPTIONS | Options::ENABLE_WIKILINKS
    } else {
        OPTIONS
    };
    let mut events = md.with_options(options).map(|mut e| {
        if let Event::Start(
            Tag::Link {
                link_type: pulldown_cmark::LinkType::WikiLink { .. },
                dest_url,
                ..
            }
            | Tag::Image {
                link_type: pulldown_cmark::LinkType::WikiLink { .. },
                dest_url,
                ..
            },
        ) = &mut e
        {
            *dest_url = format!("md-wiki:{dest_url}").into();
        }
        e
    });
    let mut nodes = builder.parse(&mut events, 0, &Format::default())?;
    if nodes.is_empty() {
        nodes.push(builder.paragraph("")?);
    }
    let mut root = builder.block("NodeDocument", nodes)?;
    root["Properties"]["type"] = json!("doc");
    root["Spec"] = json!("2");
    siyuan::write_title(&mut root, title)?;
    Ok(root)
}
