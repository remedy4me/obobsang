use crate::{Error, Result};
use html5ever::tokenizer::{
    BufferQueue, StartTag, Tag, Token, TokenSink, TokenSinkResult, Tokenizer,
};
use serde_json::Value;
use std::cell::RefCell;

const BAD: Error = Error::Invalid("媒体来源无效，仅支持当前文档可见的本地附件");
const TIME: Error = Error::Invalid("时间片段无效，请使用 #t=秒数 或 #t=开始,结束");
pub(super) const LIMIT: u64 = 360_000_000;

fn attr<'a>(tag: &'a Tag, key: &str) -> &'a str {
    tag.attrs
        .iter()
        .find(|a| &*a.name.local == key)
        .map(|a| a.value.trim())
        .unwrap_or_default()
}
#[derive(Default)]
struct State {
    opened: bool,
    closed: bool,
    invalid: bool,
    primary: String,
    fallback: Option<String>,
}
struct Sink {
    kind: &'static str,
    state: RefCell<State>,
}
impl TokenSink for Sink {
    type Handle = ();
    fn process_token(&self, token: Token, _: u64) -> TokenSinkResult<()> {
        let mut s = self.state.borrow_mut();
        match token {
            Token::TagToken(tag)
                if !s.opened && tag.kind == StartTag && &*tag.name == self.kind =>
            {
                s.opened = true;
                s.closed = tag.self_closing;
                let src = attr(&tag, "src");
                s.primary = if src.is_empty() {
                    attr(&tag, "data-src")
                } else {
                    src
                }
                .into();
            }
            Token::TagToken(tag) if s.opened && !s.closed => match (&*tag.name, tag.kind) {
                (name, html5ever::tokenizer::EndTag) if name == self.kind => s.closed = true,
                ("source", StartTag) if s.primary.is_empty() => {
                    let src = attr(&tag, "src");
                    if !src.is_empty() && s.fallback.replace(src.to_owned()).is_some() {
                        s.invalid = true
                    }
                }
                ("source" | "track" | "img", StartTag) => {}
                _ => s.invalid = true,
            },
            Token::CommentToken(_) | Token::EOFToken => {}
            Token::CharacterTokens(s0) if s0.trim().is_empty() || s.opened && !s.closed => {}
            _ => s.invalid = true,
        }
        TokenSinkResult::Continue
    }
}
pub(crate) fn element(data: &str, kind: &'static str) -> Result<String> {
    // Tokenization has no DOM, parser scripting, URL resolution or fetches.
    if data.len() > 8192 || data.matches('=').count() > 128 {
        return Err(BAD);
    }
    let input = BufferQueue::default();
    input.push_back(data.into());
    let parser = Tokenizer::new(
        Sink {
            kind,
            state: RefCell::new(State::default()),
        },
        Default::default(),
    );
    let _ = parser.feed(&input);
    parser.end();
    let s = parser.sink.state.into_inner();
    if s.invalid || !s.opened {
        return Err(BAD);
    }
    if s.primary.is_empty() {
        s.fallback.ok_or(BAD)
    } else {
        Ok(s.primary)
    }
}
fn second(raw: &str) -> Result<u64> {
    if raw.is_empty() || raw.len() > 12 || !raw.bytes().all(|c| c.is_ascii_digit() || c == b'.') {
        return Err(TIME);
    }
    let (whole, fraction) = raw.split_once('.').unwrap_or((raw, ""));
    if fraction.len() > 3 || raw.ends_with('.') || fraction.contains('.') {
        return Err(TIME);
    }
    let s = whole.parse::<u64>().map_err(|_| TIME)?;
    let ms = if fraction.is_empty() {
        0
    } else {
        fraction.parse::<u64>().map_err(|_| TIME)? * 10u64.pow(3 - fraction.len() as u32)
    };
    let value = s * 1000 + ms;
    if value > LIMIT {
        return Err(TIME);
    }
    Ok(value)
}
fn time(raw: &str) -> Result<u64> {
    if !raw.contains(':') {
        return second(raw);
    }
    let mut fields = raw.split(':');
    let hours = fields.next().ok_or(TIME)?;
    let minutes = fields.next().ok_or(TIME)?;
    let seconds = fields.next().ok_or(TIME)?;
    if hours.len() != 2
        || minutes.len() != 2
        || !hours
            .bytes()
            .chain(minutes.bytes())
            .all(|c| c.is_ascii_digit())
        || fields.next().is_some()
        || seconds.split('.').next().unwrap_or_default().len() != 2
    {
        return Err(TIME);
    }
    let m = second(minutes)?;
    let s = second(seconds)?;
    if m >= 60000 || s >= 60000 {
        return Err(TIME);
    }
    Ok(second(hours)? * 3600 + m * 60 + s)
}
fn fragment(hash: &str) -> Result<(u64, Option<u64>)> {
    let value = hash.strip_prefix("t=").ok_or(TIME)?;
    let value = value.strip_prefix("npt:").unwrap_or(value);
    if let Some((begin, end)) = value.split_once(',') {
        let start = if begin.is_empty() { 0 } else { time(begin)? };
        let stop = time(end)?;
        if stop <= start {
            return Err(TIME);
        }
        Ok((start, Some(stop)))
    } else {
        Ok((time(value)?, None))
    }
}
pub(crate) fn mime(path: &str) -> Option<&'static str> {
    let ext = path.rsplit_once('.')?.1.to_ascii_lowercase();
    Some(match ext.as_str() {
        "wav" => "audio/wav",
        "mp3" => "audio/mpeg",
        "ogg" | "oga" => "audio/ogg",
        "m4a" => "audio/mp4",
        "aac" => "audio/aac",
        "flac" => "audio/flac",
        "weba" => "audio/webm",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "mkv" => "video/x-matroska",
        _ => return None,
    })
}

pub(super) struct Source {
    pub key: String,
    pub literal: String,
    pub folder: Option<String>,
    pub mime: &'static str,
    pub start: Option<u64>,
    pub end: Option<u64>,
}
impl Source {
    pub fn parse(root: &Value, path: &[usize]) -> Result<Self> {
        if path.is_empty() || path.len() > 96 {
            return Err(BAD);
        }
        let mut node = root;
        for &step in path {
            node = node["Children"].get(step).ok_or(BAD)?;
        }
        let kind = node["Type"].as_str().ok_or(BAD)?;
        let raw = match kind {
            "NodeAudio" => element(node["Data"].as_str().ok_or(BAD)?, "audio")?,
            "NodeVideo" => element(node["Data"].as_str().ok_or(BAD)?, "video")?,
            "NodeLink" => {
                let mut dest = node["Children"]
                    .as_array()
                    .ok_or(BAD)?
                    .iter()
                    .filter(|n| n["Type"] == "NodeLinkDest");
                let href = dest.next().and_then(|n| n["Data"].as_str()).ok_or(BAD)?;
                if dest.next().is_some() {
                    return Err(BAD);
                }
                href.to_owned()
            }
            "NodeTextMark"
                if node["TextMarkType"]
                    .as_str()
                    .is_some_and(|v| v.split_whitespace().any(|s| s == "a")) =>
            {
                node["TextMarkAHref"].as_str().ok_or(BAD)?.to_owned()
            }
            _ => return Err(BAD),
        };
        if raw.len() > 2048 || !raw.starts_with("assets/") {
            return Err(BAD);
        }
        let (href, start, end) = if let Some((href, hash)) = raw.split_once('#') {
            let (start, end) = fragment(hash)?;
            (href, Some(start), end)
        } else {
            (raw.as_str(), None, None)
        };
        let (literal, folder) = if let Some((literal, query)) = href.split_once('?') {
            let folder = query
                .strip_prefix("box=")
                .filter(|s| crate::api::valid(s))
                .ok_or(BAD)?;
            (literal, Some(folder.to_owned()))
        } else {
            (href, None)
        };
        let key = crate::assets::unescape(literal);
        if key.contains(['%', ':', '\\', '"'])
            || key.chars().any(char::is_control)
            || key.split('/').count() != literal.split('/').count()
            || key
                .split('/')
                .any(|p| p.trim() != p || matches!(p, "" | "." | ".."))
        {
            return Err(BAD);
        }
        let mime = mime(&key).ok_or(Error::Invalid("暂不支持该音视频格式"))?;
        if (kind == "NodeAudio" && !mime.starts_with("audio/"))
            || (kind == "NodeVideo" && !mime.starts_with("video/"))
        {
            return Err(BAD);
        }
        Ok(Self {
            key,
            literal: literal.to_owned(),
            folder,
            mime,
            start,
            end,
        })
    }
    pub fn link(&self, ms: u64) -> Result<String> {
        if ms > LIMIT
            || ms < self.start.unwrap_or_default()
            || self.end.is_some_and(|end| ms >= end)
        {
            return Err(TIME);
        }
        // Encode each path component. Keep query and fragment separators structural.
        let mut href = String::new();
        for b in self.key.bytes() {
            if matches!(b,b'a'..=b'z'|b'A'..=b'Z'|b'0'..=b'9'|b'/'|b'.'|b'_'|b'-'|b'~') {
                href.push(b as char)
            } else {
                href.push_str(&format!("%{b:02X}"))
            }
        }
        if let Some(folder) = &self.folder {
            href.push_str(&format!("?box={folder}"))
        }
        href.push_str(&format!("#t={}.{:03}", ms / 1000, ms % 1000));
        if let Some(end) = self.end {
            href.push_str(&format!(",{}.{:03}", end / 1000, end % 1000))
        }
        Ok(href)
    }
}
