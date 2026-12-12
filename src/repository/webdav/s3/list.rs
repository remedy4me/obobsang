//! Bounded ListObjects v1 reader. The only keys that can become request
//! targets after a listing are validated sequence numbers and snapshot IDs.
use super::{BAD_LIST, Result};
use quick_xml::{Reader, events::Event};
use std::collections::HashMap;

pub(super) const PREFIX: &str = "repo/refs/latest";
const ESCAPED: &str = "repo%2Frefs%2Flatest";

pub(super) struct Page {
    pub entries: Vec<(String, String)>,
    pub next: Option<String>,
}

fn chars(data: &[u8]) -> Result<&str> {
    std::str::from_utf8(data).map_err(|_| BAD_LIST)
}

pub(super) fn url(root: &str, marker: &str) -> String {
    // Both parameters and their values are canonical before SigV4 signing.
    let marker = if marker.is_empty() {
        String::new()
    } else {
        format!("marker={}&", marker.replace('/', "%2F"))
    };
    format!("{root}?{marker}max-keys=1000&prefix={ESCAPED}")
}

fn unique(fields: &mut HashMap<String, String>, name: String, value: String) -> Result<()> {
    if fields.insert(name, value).is_some() {
        return Err(BAD_LIST);
    }
    Ok(())
}

pub(super) fn parse(bytes: &[u8], bucket: &str, marker: &str) -> Result<Page> {
    let mut reader = Reader::from_str(chars(bytes)?);
    reader.config_mut().expand_empty_elements = true;
    let mut stack = Vec::<String>::new();
    let mut text = String::new();
    let mut root = HashMap::new();
    let mut item = HashMap::<String, String>::new();
    let mut entries = Vec::new();
    let mut finished = false;
    loop {
        match reader.read_event().map_err(|_| BAD_LIST)? {
            Event::Start(start) => {
                let name = start.name().as_ref().to_owned();
                if finished
                    || name.len() > 128
                    || stack.len() >= 6
                    || !text.trim().is_empty()
                    || (stack.is_empty() && name != "ListBucketResult")
                    || (name == "Contents" && stack.len() != 1)
                    || (name == "CommonPrefixes" || name == "EncodingType")
                {
                    return Err(BAD_LIST);
                }
                text.clear();
                stack.push(name);
            }
            Event::Text(data) => text.push_str(data.as_ref()),
            Event::GeneralRef(data) => {
                text.push(match data.as_ref() {
                    "quot" => '"',
                    "apos" => '\'',
                    "amp" => '&',
                    "lt" => '<',
                    "gt" => '>',
                    _ => data
                        .resolve_char_ref()
                        .map_err(|_| BAD_LIST)?
                        .ok_or(BAD_LIST)?,
                });
            }
            Event::End(_) => {
                let name = stack.pop().ok_or(BAD_LIST)?;
                let value = std::mem::take(&mut text);
                match stack.len() {
                    0 => finished = true,
                    1 if name == "Contents" => {
                        let key = item.remove("Key").ok_or(BAD_LIST)?;
                        let etag = item.remove("ETag").ok_or(BAD_LIST)?;
                        if item.remove("Size").as_deref() != Some("40") || entries.len() >= 1000 {
                            return Err(BAD_LIST);
                        }
                        entries.push((key, etag));
                    }
                    1 if matches!(
                        name.as_str(),
                        "Name" | "Prefix" | "Marker" | "NextMarker" | "IsTruncated"
                    ) =>
                    {
                        unique(&mut root, name, value)?;
                    }
                    2 if stack[1] == "Contents"
                        && matches!(name.as_str(), "Key" | "Size" | "ETag") =>
                    {
                        unique(&mut item, name, value)?;
                    }
                    _ => (),
                }
            }
            Event::Decl(_) if stack.is_empty() && !finished => (),
            Event::Eof if finished && stack.is_empty() && text.trim().is_empty() => break,
            _ => return Err(BAD_LIST),
        }
        if text.len() > 4096 {
            return Err(BAD_LIST);
        }
    }
    if root.get("Name").map(String::as_str) != Some(bucket)
        || root.get("Prefix").map(String::as_str) != Some(PREFIX)
        || root.get("Marker").is_some_and(|m| m != marker)
    {
        return Err(BAD_LIST);
    }
    let next = match root.get("IsTruncated").map(String::as_str) {
        Some("false") => None,
        Some("true") => {
            let last = &entries.last().ok_or(BAD_LIST)?.0;
            if root
                .get("NextMarker")
                .is_some_and(|m| !m.is_empty() && m != last)
                || last.as_str() <= marker
            {
                return Err(BAD_LIST);
            }
            Some(last.clone())
        }
        _ => return Err(BAD_LIST),
    };
    Ok(Page { entries, next })
}
