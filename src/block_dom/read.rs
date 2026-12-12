use super::{INVALID, JOINER, LARGE, LIMIT, MAX_DEPTH, ZW, joined, property, render_many};
use crate::{Result, siyuan};
use base64::{Engine, engine::general_purpose::STANDARD};
use html5ever::tokenizer::{BufferQueue, StartTag, Token, TokenSink, TokenSinkResult, Tokenizer};
use serde_json::{Value, json};
use std::{cell::RefCell, collections::BTreeMap};

// Deliberately no browser tree builder, HTML error recovery, CSS or URL
// resolution. Every end tag must close the exact element on the stack.
#[derive(Default, PartialEq)]
pub(crate) struct Element {
    pub(crate) tag: String,
    pub(crate) attrs: BTreeMap<String, String>,
    pub(crate) children: Vec<Element>,
    pub(crate) text: String,
}
impl Element {
    fn get(&self, k: &str) -> Result<&str> {
        self.attrs.get(k).map(String::as_str).ok_or(INVALID)
    }
    fn child(&self, index: usize) -> Result<&Self> {
        self.children.get(index).ok_or(INVALID)
    }
    fn content(&self) -> Result<&str> {
        match self.children.as_slice() {
            [] => Ok(""),
            [t] if t.tag.is_empty() => Ok(&t.text),
            _ => Err(INVALID),
        }
    }
    fn push(&mut self, s: &str) {
        if s.is_empty() {
            return;
        }
        if let Some(last) = self.children.last_mut()
            && last.tag.is_empty()
        {
            last.text.push_str(s)
        } else {
            self.children.push(Element {
                text: s.into(),
                ..Default::default()
            })
        }
    }
}
struct Tree {
    html: bool,
    stack: Vec<Element>,
    count: usize,
    error: bool,
}
impl Tree {
    fn token(&mut self, token: Token) -> Result<()> {
        self.count += 1;
        if self.count > 500_000 {
            return Err(LARGE);
        }
        match token {
            Token::CharacterTokens(t) => self.stack.last_mut().ok_or(INVALID)?.push(&t),
            Token::TagToken(tag) if tag.kind == StartTag => {
                let name = tag.name.as_ref();
                if name == "br" && tag.attrs.is_empty() {
                    self.stack.last_mut().ok_or(INVALID)?.push("\n");
                    return Ok(());
                }
                let allowed = if self.html {
                    matches!(
                        name,
                        "html"
                            | "body"
                            | "div"
                            | "p"
                            | "span"
                            | "h1"
                            | "h2"
                            | "h3"
                            | "h4"
                            | "h5"
                            | "h6"
                            | "strong"
                            | "b"
                            | "i"
                            | "em"
                            | "del"
                            | "strike"
                            | "s"
                            | "u"
                            | "mark"
                            | "code"
                            | "a"
                    )
                } else {
                    matches!(name, "div" | "span" | "svg" | "use")
                };
                if !allowed
                    || tag.self_closing
                    || tag.attrs.len() > 80
                    || self.stack.len() > MAX_DEPTH + 12
                {
                    return Err(INVALID);
                }
                let mut e = Element {
                    tag: name.to_string(),
                    ..Default::default()
                };
                for attr in tag.attrs {
                    let key = attr.name.local.to_string();
                    if key.len() > 150 || e.attrs.insert(key, attr.value.to_string()).is_some() {
                        return Err(INVALID);
                    }
                }
                self.stack.push(e);
            }
            Token::TagToken(tag) => {
                let mut el = self.stack.pop().ok_or(INVALID)?;
                if *tag.name != el.tag || !tag.attrs.is_empty() || tag.self_closing {
                    return Err(INVALID);
                }
                if !self.html
                    && el.attrs.get("class").is_some_and(|s| s == "protyle-attr")
                    && el.children.is_empty()
                {
                    el.push(&ZW.to_string())
                }
                if !self.html
                    && el.attrs.contains_key("data-node-id")
                    && let Some(id) = el.attrs.remove("parent-heading")
                    && !crate::api::valid(&id)
                {
                    return Err(INVALID);
                }
                if !self.html
                    && self.stack.len() == 1
                    && let Some(index) = el.attrs.remove("data-node-index")
                    && index.parse::<u32>().ok().is_none_or(|n| n == 0)
                {
                    return Err(INVALID);
                }
                self.stack.last_mut().ok_or(INVALID)?.children.push(el);
            }
            Token::EOFToken => (),
            _ => return Err(INVALID),
        }
        Ok(())
    }
}
struct Sink(RefCell<Tree>);
impl TokenSink for Sink {
    type Handle = ();
    fn process_token(&self, token: Token, _: u64) -> TokenSinkResult<()> {
        let mut state = self.0.borrow_mut();
        if !state.error && state.token(token).is_err() {
            state.error = true
        }
        TokenSinkResult::Continue
    }
}
// html5ever checks duplicate names linearly before delivering a tag.
// Bound the number of attributes *before* tokenization, including malformed
// tags. Native BlockDOM always quotes values, which may contain raw '<' or
// '>' in Lute formulas. Reject unquoted values instead of recovering HTML.
fn bounded_tags(mut rest: &str) -> Result<()> {
    while let Some((_, tag)) = rest.split_once('<') {
        let mut count = 0;
        let mut chars = tag.char_indices();
        loop {
            let (i, c) = chars.next().ok_or(INVALID)?;
            match c {
                '>' => {
                    rest = &tag[i + 1..];
                    break;
                }
                '=' => {
                    let (_, quote @ ('\'' | '"')) = chars.next().ok_or(INVALID)? else {
                        return Err(INVALID);
                    };
                    chars.find(|(_, c)| *c == quote).ok_or(INVALID)?;
                    count += 1;
                }
                ' ' | '\n' | '\t' | '\r' | '/' => count += 1,
                '-' | ':' | 'a'..='z' | 'A'..='Z' | '0'..='9' => (),
                _ => return Err(INVALID),
            }
            if count > 256 {
                return Err(LARGE);
            }
        }
    }
    Ok(())
}

fn tokenize(dom: &str) -> Result<Vec<Element>> {
    tree(dom, false)
}
pub(crate) fn tree(dom: &str, html: bool) -> Result<Vec<Element>> {
    if dom.len() > LIMIT {
        return Err(LARGE);
    }
    bounded_tags(dom)?;
    let queue = BufferQueue::default();
    queue.push_back(dom.into());
    let parser = Tokenizer::new(
        Sink(RefCell::new(Tree {
            html,
            stack: vec![Element::default()],
            count: 0,
            error: false,
        })),
        Default::default(),
    );
    let _ = parser.feed(&queue);
    parser.end();
    let mut tree = parser.sink.0.into_inner();
    if tree.error || tree.stack.len() != 1 {
        return Err(INVALID);
    }
    let mut roots = tree.stack.pop().ok_or(INVALID)?.children;
    if !html {
        roots.retain(|n| {
            !n.tag.is_empty() || !n.text.trim_matches([' ', '\r', '\n', '\t']).is_empty()
        });
    }
    Ok(roots)
}

fn inline(e: &Element) -> Result<Vec<Value>> {
    let mut nodes = Vec::new();
    for child in &e.children {
        if child.tag.is_empty() {
            nodes.push(json!({"Type":"NodeText","Data":child.text}));
            continue;
        }
        if child.tag != "span" {
            return Err(INVALID);
        }
        let t = child.get("data-type")?;
        let mut part = json!({"Type":"NodeTextMark","TextMarkType":t});
        let has = |k: &str| t.split_whitespace().any(|s| s == k);
        if has("block-ref") {
            part["TextMarkBlockRefID"] = json!(child.get("data-id")?);
            part["TextMarkBlockRefSubtype"] = json!(child.get("data-subtype")?);
        } else if has("a") {
            part["TextMarkAHref"] = json!(siyuan::encode_mark(child.get("data-href")?));
            if let Ok(title) = child.get("data-title") {
                part["TextMarkATitle"] = json!(siyuan::encode_mark(title))
            }
        }
        if has("inline-math") {
            part["TextMarkInlineMathContent"] =
                json!(siyuan::encode_mark(child.get("data-content")?));
        } else {
            let value = child.content()?;
            let value = if joined(t) {
                value.strip_prefix(JOINER).ok_or(INVALID)?
            } else {
                value
            };
            part["TextMarkTextContent"] = json!(siyuan::encode_mark(value));
        }
        if let Ok(style) = child.get("style") {
            part["Properties"] = json!({"style":style});
            nodes.push(part);
            nodes.push(
                json!({"Type":"NodeKramdownSpanIAL","Data":format!("{{: style=\"{style}\"}}")}),
            );
        } else {
            nodes.push(part)
        }
    }
    Ok(nodes)
}

fn list_data(e: &Element, item: bool) -> Result<Value> {
    let t = e.get("data-subtype")?;
    let mut data = match t {
        "u" => json!({}),
        "o" => json!({"Typ":1}),
        "t" => json!({"Typ":3}),
        _ => return Err(INVALID),
    };
    if item {
        let marker = e.get("data-marker")?;
        data["Marker"] = json!(STANDARD.encode(marker));
        if t == "o" {
            data["Num"] = json!(
                marker
                    .strip_suffix('.')
                    .ok_or(INVALID)?
                    .parse::<u32>()
                    .map_err(|_| INVALID)?
            );
            data["Delimiter"] = json!(46);
        } else {
            data["BulletChar"] = json!(42)
        }
    }
    Ok(data)
}

fn block(e: &Element, depth: usize) -> Result<Value> {
    if depth > MAX_DEPTH || e.tag != "div" {
        return Err(INVALID);
    }
    let kind = e.get("data-type")?;
    let id = e.get("data-node-id")?;
    let mut node = json!({"ID":id,"Type":kind,"Properties":{"id":id}});
    for (k, v) in &e.attrs {
        // All remaining input is checked by the final structural comparison.
        if property(k) {
            node["Properties"][k] = json!(siyuan::encode_mark(v))
        }
    }
    let mut nodes = vec![];
    match kind {
        "NodeHeading" | "NodeParagraph" => {
            if kind == "NodeHeading" {
                node["HeadingLevel"] = json!(
                    e.get("data-subtype")?
                        .strip_prefix('h')
                        .ok_or(INVALID)?
                        .parse::<u8>()
                        .map_err(|_| INVALID)?
                )
            }
            nodes = inline(e.child(0)?)?;
        }
        "NodeThematicBreak" => (),
        "NodeMathBlock" => {
            nodes = vec![
                json!({"Type":"NodeMathBlockOpenMarker"}),
                json!({"Type":"NodeMathBlockContent","Data":e.get("data-content")?}),
                json!({"Type":"NodeMathBlockCloseMarker"}),
            ]
        }
        "NodeCodeBlock" => {
            let language = e.child(0)?.child(0)?.content()?;
            let code = e.child(1)?.child(1)?.content()?;
            let size = code
                .split(|c| c != '`')
                .map(str::len)
                .max()
                .unwrap_or(0)
                .saturating_add(1)
                .max(3);
            if size > 4096 {
                return Err(LARGE);
            }
            let fence = "`".repeat(size);
            node["IsFencedCodeBlock"] = json!(true);
            nodes = vec![
                json!({"Type":"NodeCodeBlockFenceOpenMarker","Data":fence}),
                json!({"Type":"NodeCodeBlockFenceInfoMarker","CodeBlockInfo":STANDARD.encode(language)}),
                json!({"Type":"NodeCodeBlockCode","Data":code}),
                json!({"Type":"NodeCodeBlockFenceCloseMarker","Data":fence}),
            ];
        }
        "NodeList" | "NodeListItem" | "NodeBlockquote" => {
            let item = kind == "NodeListItem";
            if kind == "NodeBlockquote" {
                nodes.push(json!({"Type":"NodeBlockquoteMarker","Data":">"}));
            } else {
                node["ListData"] = list_data(e, item)?;
                if item && e.get("data-subtype")? == "t" {
                    let done = e.get("data-task")? == "X";
                    nodes.push(
                        json!({"Type":"NodeTaskListItemMarker","TaskListItemChecked":done,
                        "TaskListItemMarker":if done {88}else{32}}),
                    );
                }
            }
            for sub in e
                .children
                .get(usize::from(item)..e.children.len().saturating_sub(1))
                .ok_or(INVALID)?
            {
                nodes.push(block(sub, depth + 1)?);
            }
        }
        _ => return Err(INVALID),
    }
    if !nodes.is_empty() {
        node["Children"] = Value::Array(nodes)
    }
    Ok(node)
}

/// Parse complete native BlockDOM blocks. Apart from top-level display
/// indexes and optional empty attribute spacers, even editor decorations
/// must agree with our regenerated tree. Extra nodes cannot disappear.
pub fn parse(dom: &str) -> Result<Vec<Value>> {
    let tree = tokenize(dom)?;
    let blocks = tree
        .iter()
        .map(|node| block(node, 0))
        .collect::<Result<Vec<_>>>()?;
    if tokenize(&render_many(&blocks)?)? != tree {
        return Err(INVALID);
    }
    Ok(blocks)
}
