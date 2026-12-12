//! Tokenize only. No HTML rendering, script evaluation, or URL resolution.
use super::{LIMIT, Result};
use html5ever::tokenizer::{
    BufferQueue, StartTag, Token, TokenSink, TokenSinkResult, Tokenizer, states::RawKind,
};
use std::cell::RefCell;

#[derive(Default)]
struct Sink(RefCell<Vec<(&'static str, String)>>);
impl TokenSink for Sink {
    type Handle = ();
    fn process_token(&self, token: Token, _: u64) -> TokenSinkResult<()> {
        if let Token::TagToken(tag) = token
            && tag.kind == StartTag
        {
            let mut links = self.0.borrow_mut();
            for attr in tag.attrs {
                let value = attr.value.trim();
                match attr.name.local.as_ref() {
                    "src" | "href" | "poster" | "data-src" | "data" => {
                        links.push(("html", value.to_owned()))
                    }
                    key if key == "data-assets" || key.starts_with("custom-data-assets") => {
                        for p in value.split([',', ' ']) {
                            if p.starts_with("assets/") {
                                links.push(("attribute", p.to_owned()))
                            }
                        }
                    }
                    _ => {}
                }
            }
            match tag.name.as_ref() {
                "script" => return TokenSinkResult::RawData(RawKind::ScriptData),
                "style" | "iframe" | "textarea" | "title" => {
                    return TokenSinkResult::RawData(RawKind::Rawtext);
                }
                _ => {}
            }
        }
        TokenSinkResult::Continue
    }
}
pub(super) fn destinations(html: &str) -> Result<Vec<(&'static str, String)>> {
    // Duplicate-attribute checking in html5ever is linear per attribute.
    if html.len() > 256 * 1024 || html.matches('=').count() > 2048 {
        return Err(LIMIT);
    }
    let queue = BufferQueue::default();
    queue.push_back(html.into());
    let parser = Tokenizer::new(Sink::default(), Default::default());
    let _ = parser.feed(&queue);
    parser.end();
    Ok(parser.sink.0.into_inner())
}
