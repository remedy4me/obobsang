use crate::{Draft, Error, Result, Store, blocks, siyuan};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag};
use serde::Deserialize;
use serde_json::{Value, json};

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
                    let mut events = Parser::new_ext(
                        &normalized,
                        Options::ENABLE_STRIKETHROUGH
                            | Options::ENABLE_TASKLISTS
                            | Options::ENABLE_TABLES,
                    );
                    builder.parse(&mut events, 0, &Format::default())?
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
        let mut node = json!({"Type":"NodeTextMark","TextMarkTextContent":text});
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
    fn parse(
        &mut self,
        events: &mut Parser<'_>,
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
    nodes
        .iter()
        .map(|n| {
            n["Data"]
                .as_str()
                .or_else(|| n["TextMarkTextContent"].as_str())
                .unwrap_or_default()
        })
        .collect()
}
