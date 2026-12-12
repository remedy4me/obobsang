//! SiYuan assets/ocr-texts.json. The caller must supply the resolved reference:
//! assets/path for global files, assets/path?box=... for notebook files.
//! Document-local images have no distinct key in this format.
use crate::{Error, Result};
use serde::de::{self, Deserializer, MapAccess, Visitor};
use std::{borrow::Cow, collections::BTreeMap, fmt};

pub(crate) const MAX_CACHE: usize = 32 * 1024 * 1024;
const TOO_LARGE: Error = Error::Invalid("图片文字缓存超过 32 MiB");

#[derive(Default)]
pub struct Cache {
    rows: BTreeMap<String, String>,
    text_bytes: usize,
    // Only noncanonical keys need an index. Keep their original spelling on export.
    aliases: BTreeMap<String, Vec<String>>,
}

impl Cache {
    pub fn parse(raw: &[u8]) -> Result<Self> {
        if raw.len() > MAX_CACHE {
            return Err(TOO_LARGE);
        }
        struct Rows;
        impl<'de> Visitor<'de> for Rows {
            type Value = Cache;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a map of asset references to OCR text")
            }

            fn visit_map<M: MapAccess<'de>>(
                self,
                mut map: M,
            ) -> std::result::Result<Cache, M::Error> {
                let mut cache = Cache::default();
                while let Some((name, text)) = map.next_entry::<String, String>()? {
                    cache.text_bytes += text.len();
                    let key = asset_key(&name);
                    if key != name {
                        cache
                            .aliases
                            .entry(key.into_owned())
                            .or_default()
                            .push(name.clone());
                    }
                    if cache.rows.insert(name, text).is_some() {
                        return Err(de::Error::custom("duplicate OCR key"));
                    }
                }
                Ok(cache)
            }
        }

        let mut parser = serde_json::Deserializer::from_slice(raw);
        let invalid = |_| Error::Invalid("OCR 缓存不是有效的字符串映射，或存在重复键");
        let cache = parser.deserialize_map(Rows).map_err(invalid)?;
        parser.end().map_err(invalid)?;
        Ok(cache)
    }

    /// Includes conflicting legacy aliases, even when no text can be selected.
    pub fn contains(&self, reference: &str) -> bool {
        let key = asset_key(reference);
        self.rows.contains_key(key.as_ref()) || self.aliases.contains_key(key.as_ref())
    }

    fn unanimous(&self, key: &str) -> Result<Option<&str>> {
        let aliases = self
            .aliases
            .get(key)
            .into_iter()
            .flatten()
            .map(|name| &self.rows[name]);
        let mut values = self.rows.get(key).into_iter().chain(aliases);
        let first = values.next();
        if values.any(|value| Some(value) != first) {
            return Err(Error::Invalid(
                "同一资源的 OCR 缓存别名内容冲突，已保留原始数据",
            ));
        }
        Ok(first.map(String::as_str))
    }

    pub fn get(&self, reference: &str) -> Option<&str> {
        let key = asset_key(reference);
        // Go checks the canonical and then exact key. When a caller has only
        // the resolved path, also accept aliases that all agree in this scope.
        self.rows
            .get(key.as_ref())
            .or_else(|| self.rows.get(reference))
            .map(String::as_str)
            .or_else(|| self.unanimous(&key).ok().flatten())
    }

    pub fn set(&mut self, reference: &str, text: &str) -> Result<()> {
        let key = asset_key(reference);
        let old_len = self.unanimous(&key)?.map_or(0, str::len);
        let aliases = self.aliases.get(key.as_ref()).map_or(0, Vec::len);
        let previous = aliases + usize::from(self.rows.contains_key(key.as_ref()));
        // A small input can contain thousands of aliases for an empty value.
        // Check their aggregate size before copying the replacement into each.
        let next = (self.text_bytes - old_len * previous)
            .saturating_add(text.len().saturating_mul(aliases + 1));
        if next > MAX_CACHE {
            return Err(TOO_LARGE);
        }
        self.text_bytes = next;
        // Keep legacy readers in sync, without changing any other scope.
        if let Some(names) = self.aliases.get(key.as_ref()) {
            for name in names {
                self.rows.insert(name.clone(), text.to_owned());
            }
        }
        self.rows.insert(key.into_owned(), text.to_owned());
        Ok(())
    }

    pub fn encode(&self) -> Result<Vec<u8>> {
        // Escaping control characters can multiply the byte count. Bound
        // the serialized buffer itself instead of checking after allocation.
        struct Limited(Vec<u8>);
        impl std::io::Write for Limited {
            fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                if buf.len() > MAX_CACHE - self.0.len() {
                    return Err(std::io::Error::other("OCR cache size limit"));
                }
                self.0.extend_from_slice(buf);
                Ok(buf.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let mut buffer = Limited(Vec::new());
        serde_json::to_writer(&mut buffer, &self.rows).map_err(|_| TOO_LARGE)?;
        Ok(buffer.0)
    }
}

// Match net/url.ParseQuery. A malformed escape in *any* field means that
// OCRAssetKey preserves the entire query instead of falling back to global.
fn unescape(raw: &str) -> Option<Vec<u8>> {
    let mut result = Vec::with_capacity(raw.len());
    let mut bytes = raw.bytes();
    while let Some(b) = bytes.next() {
        result.push(match b {
            b'+' => b' ',
            b'%' => {
                let high = (bytes.next()? as char).to_digit(16)?;
                let low = (bytes.next()? as char).to_digit(16)?;
                (high * 16 + low) as u8
            }
            _ => b,
        });
    }
    Some(result)
}

fn query_box(query: &str) -> Option<Vec<u8>> {
    if query.contains(';') {
        return None;
    }
    let mut first = None;
    for pair in query.split('&') {
        let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
        let value = unescape(value)?;
        if unescape(name)? == b"box" && first.is_none() {
            first = Some(value);
        }
    }
    Some(first.unwrap_or_default())
}

// TrimSpace treats non-UTF8 bytes as non-whitespace and never replaces them.
// Only the valid UTF-8 prefix and suffix can contribute surrounding spaces.
fn trim_box(id: &[u8]) -> &[u8] {
    let mut chunks = id.utf8_chunks();
    let Some(first) = chunks.next() else {
        return id;
    };
    let head = first.valid();
    if first.invalid().is_empty() {
        return head.trim().as_bytes();
    }
    let tail = chunks
        .last()
        .filter(|c| c.invalid().is_empty())
        .map_or("", |c| c.valid());
    let left = head.len() - head.trim_start().len();
    let right = tail.len() - tail.trim_end().len();
    &id[left..id.len() - right]
}

fn asset_key(reference: &str) -> Cow<'_, str> {
    let raw = reference.split('#').next().unwrap_or_default();
    let Some((path, query)) = raw.split_once('?') else {
        return Cow::Borrowed(raw);
    };
    if !path.starts_with("assets/") {
        return Cow::Borrowed(raw);
    }
    let Some(id) = query_box(query) else {
        return Cow::Borrowed(raw);
    };
    let id = trim_box(&id);
    if id.is_empty() {
        return Cow::Borrowed(path);
    }
    let mut key = format!("{path}?box=");
    const HEX: &[u8] = b"0123456789ABCDEF";
    for &b in id {
        match b {
            b' ' => key.push('+'),
            b'-' | b'_' | b'.' | b'~' | b'0'..=b'9' | b'a'..=b'z' | b'A'..=b'Z' => {
                key.push(b as char)
            }
            _ => {
                key.push('%');
                key.push(HEX[(b >> 4) as usize] as char);
                key.push(HEX[(b & 15) as usize] as char);
            }
        }
    }
    Cow::Owned(key)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Original kernel/util/ocr_test.go cases plus Go net/url edge cases.
    #[test]
    fn go_ocr_asset_key() {
        let path = "assets/ocr-identity-test.png";
        let id = "20261001020000-abcdefg";
        for (query, suffix) in [
            ("?page=1#fragment", ""),
            (
                "?page=1&box=20261001020000-abcdefg#fragment",
                "?box=20261001020000-abcdefg",
            ),
            (
                "?box=%2020261001020000-abcdefg%20&width=100",
                "?box=20261001020000-abcdefg",
            ),
            ("?box=first&box=second", "?box=first"),
            ("?box=&box=second", ""),
            ("?box=%invalid#fragment", "?box=%invalid"),
            ("?box=+a%2bb+c+&w=1", "?box=a%2Bb+c"),
            (
                "?%62ox=%20%E4%B9%A6%21%2F%7E+n+&width=10",
                "?box=%E4%B9%A6%21%2F~+n",
            ),
            ("?box=1&width=%xz#q", "?box=1&width=%xz"),
            ("?box=1;x=1", "?box=1;x=1"),
            ("?box=%FF&w=1", "?box=%FF"),
            ("?box=%C2%A0%FF%E3%80%80&width=10", "?box=%FF"),
            ("?box=%C2%A0%FF%20a%E3%80%80&width=10", "?box=%FF+a"),
        ] {
            let reference = format!("{path}{query}");
            assert_eq!(
                asset_key(&reference),
                format!("{path}{suffix}"),
                "{reference}"
            );
        }
        assert_eq!(asset_key(&format!("{path}#?box={id}")), path);
        assert_eq!(
            asset_key("https://example.com/image?id=first#fragment"),
            "https://example.com/image?id=first"
        );
    }

    #[test]
    fn variants_share_only_their_own_scope() {
        let mut cache = Cache::parse(b"{}").unwrap();
        let path = "assets/ocr-notebook-isolation-test.png";
        let first = format!("{path}?box=20261001020001-abcdefg");
        let second = format!("{path}?box=20261001020002-abcdefg");
        cache
            .set(&format!("{path}?page=1#fragment"), "global result")
            .unwrap();
        assert_eq!(cache.get(&format!("{path}?page=2")), Some("global result"));
        assert_eq!(
            cache.get(&format!("{path}#fragment")),
            Some("global result")
        );
        assert!(!cache.contains(&first));
        assert_eq!(cache.get(&first), None);
        assert_eq!(cache.get(&format!("{path}?box=%invalid")), None);
        cache
            .set(&format!("{first}&width=100#fragment"), "first notebook")
            .unwrap();
        cache.set(&second, "second notebook").unwrap();

        let mut cache = Cache::parse(&cache.encode().unwrap()).unwrap();
        assert_eq!(cache.get(&first), Some("first notebook"));
        assert_eq!(cache.get(&second), Some("second notebook"));
        assert_eq!(cache.get(path), Some("global result"));
        cache.set(&first, "").unwrap();
        assert!(cache.contains(&first));
        assert_eq!(cache.get(&first), Some(""));
        let first = "https://example.com/image?id=first";
        let second = "https://example.com/image?id=second";
        cache.set(&format!("{first}#fragment"), "remote").unwrap();
        assert_eq!(cache.get(first), Some("remote"));
        assert_eq!(cache.get(second), None);
    }

    #[test]
    fn legacy_scoped_alias_and_canonical_write() {
        let raw = br#"{
          "assets/ocr-legacy-scoped-test.png": "global result",
          "assets/ocr-legacy-scoped-test.png?width=100\u0026box=20261001020003-abcdefg": "legacy notebook result",
          "assets/ocr-legacy-scoped-test.png?box=20261001020006-abcdefg": "other notebook result"
        }"#;
        let alias = "assets/ocr-legacy-scoped-test.png?width=100&box=20261001020003-abcdefg";
        let scoped = "assets/ocr-legacy-scoped-test.png?box=20261001020003-abcdefg";
        let mut cache = Cache::parse(raw).unwrap();
        assert_eq!(cache.get(alias), Some("legacy notebook result"));
        assert_eq!(cache.get(scoped), Some("legacy notebook result"));
        cache.set(alias, "updated notebook result").unwrap();
        let encoded = cache.encode().unwrap();
        let values: BTreeMap<String, String> = serde_json::from_slice(&encoded).unwrap();
        assert_eq!(values[scoped], "updated notebook result");
        assert_eq!(values[alias], "updated notebook result");
        let mut cache = Cache::parse(&encoded).unwrap();
        assert_eq!(cache.get(alias), Some("updated notebook result"));
        assert_eq!(cache.get(scoped), Some("updated notebook result"));
        cache.set(scoped, "第二次编辑\nOCR 🌱").unwrap();
        assert_eq!(cache.get(alias), Some("第二次编辑\nOCR 🌱"));
        assert_eq!(
            cache.get("assets/ocr-legacy-scoped-test.png"),
            Some("global result")
        );
        assert_eq!(
            cache.get("assets/ocr-legacy-scoped-test.png?box=20261001020006-abcdefg"),
            Some("other notebook result")
        );
    }

    #[test]
    fn conflicting_aliases_cannot_be_overwritten() {
        let mut cache = Cache::parse(
            br#"{
            "assets/a.png?box=A&width=100": "first",
            "assets/a.png?page=2&box=A": "second",
            "assets/a.png?box=B": "canonical",
            "assets/a.png?width=200&box=B": "obsolete"
        }"#,
        )
        .unwrap();
        let before = cache.encode().unwrap();
        assert!(cache.contains("assets/a.png?box=A"));
        assert_eq!(cache.get("assets/a.png?box=A"), None);
        assert_eq!(cache.get("assets/a.png?box=A&width=100"), Some("first"));
        assert_eq!(cache.get("assets/a.png?width=200&box=B"), Some("canonical"));
        for reference in [
            "assets/a.png?box=A",
            "assets/a.png?page=2&box=A",
            "assets/a.png?box=B",
        ] {
            assert!(cache.set(reference, "new").is_err());
            assert_eq!(cache.encode().unwrap(), before);
        }
        assert!(!cache.contains("assets/a.png"));
        cache.set("assets/a.png", "global").unwrap();
        assert_eq!(cache.get("assets/a.png?box=A"), None);
    }

    #[test]
    fn many_aliases_do_not_amplify_an_update_past_the_import_limit() {
        let aliases: BTreeMap<_, _> = (0..128)
            .map(|n| (format!("assets/a.png?page={n}"), ""))
            .collect();
        let raw = serde_json::to_vec(&aliases).unwrap();
        let mut cache = Cache::parse(&raw).unwrap();
        assert!(cache.set("assets/a.png", &"x".repeat(256 * 1024)).is_err());
        assert_eq!(cache.encode().unwrap(), raw);
    }

    #[test]
    fn malformed_or_duplicate_maps_are_rejected_before_edits() {
        for input in [
            "",
            "null",
            "[]",
            "{}{}",
            r#"{"assets/file.png":"#,
            r#"{"assets/file.png":null}"#,
            r#"{"assets/file.png":34}"#,
            r#"{"assets/file.png":"a","assets/file.png":"a"}"#,
            r#"{"assets/file.png":"a","assets/\u0066ile.png":"b"}"#,
        ] {
            assert!(Cache::parse(input.as_bytes()).is_err(), "{input}");
        }
    }
}
