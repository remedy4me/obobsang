//! Markdown preview emits inert tokens, never HTML or a link destination.
//! A flat stream keeps the IPC payload shallow for nested lists and quotes.
use crate::{Error, Result, md_import::Markdown};
use pulldown_cmark::{Alignment, CodeBlockKind, Event, Tag};
use serde_json::{Value, json};

const MAX_BYTES: usize = 1024 * 1024;
const MAX_TOKENS: usize = 20_000;

pub fn parse(text: &str) -> Result<Value> {
    if text.len() > MAX_BYTES {
        return Err(Error::Invalid("正文超过 1 MiB，已暂停实时预览"));
    }
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let markdown = Markdown::new(&normalized);
    let parser = markdown.events();
    let mut tokens = Vec::new();
    let mut depth = 0;
    for event in parser {
        if tokens.len() >= MAX_TOKENS {
            return Err(Error::Invalid("正文元素过多，已暂停实时预览"));
        }
        let token = match event {
            Event::Start(tag) => {
                depth += 1;
                if depth > 64 {
                    return Err(Error::Invalid("正文嵌套过深，已暂停实时预览"));
                }
                match tag {
                    Tag::Paragraph => json!(["open", "p"]),
                    Tag::Heading { level, .. } => json!(["open", format!("h{}", level as u8)]),
                    Tag::BlockQuote(_) => json!(["open", "blockquote"]),
                    Tag::CodeBlock(kind) => {
                        let info = match &kind {
                            CodeBlockKind::Fenced(lang) => lang.as_ref(),
                            CodeBlockKind::Indented => "",
                        };
                        let language = info
                            .split_whitespace()
                            .next()
                            .filter(|s| {
                                s.len() <= 40
                                    && s.bytes()
                                        .all(|b| b.is_ascii_alphanumeric() || b"+#_.-".contains(&b))
                            })
                            .unwrap_or_default();
                        json!(["open", "fence", language])
                    }
                    Tag::HtmlBlock => json!(["open", "pre"]),
                    Tag::List(Some(start)) => json!(["open", "ol", start]),
                    Tag::List(None) => json!(["open", "ul"]),
                    Tag::Item => json!(["open", "li"]),
                    Tag::Table(alignments) => {
                        let columns = alignments
                            .iter()
                            .map(|a| match a {
                                Alignment::Left => "left",
                                Alignment::Right => "right",
                                Alignment::Center => "center",
                                Alignment::None => "default",
                            })
                            .collect::<Vec<_>>();
                        json!(["open", "table", columns])
                    }
                    Tag::TableHead => json!(["open", "thead"]),
                    Tag::TableRow => json!(["open", "tr"]),
                    Tag::TableCell => json!(["open", "cell"]),
                    Tag::Emphasis => json!(["open", "em"]),
                    Tag::Strong => json!(["open", "strong"]),
                    Tag::Strikethrough => json!(["open", "del"]),
                    Tag::Link { .. } => json!(["open", "link"]),
                    Tag::Image { .. } => json!(["open", "image"]),
                    _ => json!(["open", "span"]),
                }
            }
            Event::End(_) => {
                depth -= 1;
                json!(["close"])
            }
            Event::Text(s) | Event::Html(s) | Event::InlineHtml(s) => json!(["text", s.as_ref()]),
            Event::InlineMath(s) => json!(["math", s.as_ref(), false]),
            Event::DisplayMath(s) => json!(["math", s.as_ref(), true]),
            Event::Code(s) => json!(["code", s.as_ref()]),
            Event::SoftBreak => json!(["text", "\n"]),
            Event::HardBreak => json!(["br"]),
            Event::Rule => json!(["hr"]),
            Event::TaskListMarker(done) => json!(["task", done]),
            _ => return Err(Error::Invalid("暂不支持预览此元素")),
        };
        tokens.push(token);
    }
    Ok(Value::Array(tokens))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn markdown_events_preserve_nested_structure_and_language() {
        let result=parse("## 章节 🌱\n\n> **重点** 与 ~~旧文~~\n\n3. 步骤\n\n- [x] 已完成\n- [ ] 待办\n\n```rust extra\nlet x = 1;\n```").unwrap();
        let tokens = result.as_array().unwrap();
        for token in [
            json!(["open", "h2"]),
            json!(["text", "章节 🌱"]),
            json!(["open", "strong"]),
            json!(["open", "del"]),
            json!(["open", "ol", 3]),
            json!(["task", true]),
            json!(["task", false]),
            json!(["open", "fence", "rust"]),
            json!(["text", "let x = 1;\n"]),
        ] {
            assert!(tokens.contains(&token), "{token}")
        }
        assert_eq!(
            tokens.iter().filter(|v| v[0] == "open").count(),
            tokens.iter().filter(|v| v[0] == "close").count()
        );
    }
    #[test]
    fn links_images_and_html_are_inert() {
        let result=parse("[链接](javascript:alert(1)) ![图片](https://example.org/px)\n\n<script>alert(123)</script>\n\n```x\"onerror=alert(1)\na\n```").unwrap();
        let tokens = result.as_array().unwrap();
        assert!(tokens.contains(&json!(["open", "link"])));
        assert!(tokens.contains(&json!(["open", "image"])));
        assert!(tokens.contains(&json!(["open", "fence", ""])));
        assert!(
            tokens
                .iter()
                .any(|v| v[0] == "text" && v[1].as_str().unwrap().contains("<script>"))
        );
        assert!(!result.to_string().contains("javascript:"));
        assert!(!result.to_string().contains("example.org"));
    }
    #[test]
    fn table_alignments_and_inline_code() {
        let result = parse("| A | B | C |\n| :--- | :---: | ---: |\n| x | `y` | z |").unwrap();
        let tokens = result.as_array().unwrap();
        assert_eq!(
            tokens[0],
            json!(["open", "table", ["left", "center", "right"]])
        );
        assert_eq!(tokens.iter().filter(|v| v[1] == "cell").count(), 6);
        assert!(tokens.contains(&json!(["code", "y"])));
    }
    #[test]
    fn oversized_or_complex_inputs_stop_cleanly() {
        assert_eq!(parse("").unwrap(), json!([]));
        assert!(parse(&"a".repeat(MAX_BYTES + 1)).is_err());
        assert!(parse(&"> ".repeat(70)).is_err());
        assert!(parse(&"a\n\n".repeat(MAX_TOKENS / 3 + 1)).is_err());
    }
}
