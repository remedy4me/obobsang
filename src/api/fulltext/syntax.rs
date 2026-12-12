//! SQLite's built-in trigram tokenizer cannot search one or two characters.
//! Represent each scalar by one ASCII-tokenizer token: two hex digits for
//! ASCII (including spaces and punctuation), otherwise the folded scalar.
//! This preserves FTS5 phrase distances and positions without loading an
//! extension, unsafe callbacks, or embedding user input in SQL.
use crate::{Error, Result};

pub(super) fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len().saturating_mul(2));
    for c in text.chars() {
        if !out.is_empty() {
            out.push(' ');
        }
        let c = c.to_lowercase().next().unwrap_or(c);
        if c.is_ascii() {
            let digits = b"0123456789abcdef";
            out.push(digits[(c as usize) >> 4] as char);
            out.push(digits[c as usize & 15] as char);
        } else {
            out.push(c);
        }
    }
    out
}

pub(super) fn phrase(text: &str) -> String {
    format!("\"{}\"", encode(text))
}

fn column(word: &str) -> bool {
    matches!(
        word.to_ascii_lowercase().as_str(),
        "content" | "name" | "alias" | "tag"
    )
}

// Only translate lexemes. SQLite FTS5 still parses precedence, phrase
// concatenation, column sets, unary exclusion, prefix, NEAR and anchors.
// Unknown/private fields and malformed expressions never broaden the scope.
pub(super) fn expression(text: &str) -> Result<Option<String>> {
    let mut input = text;
    let mut output = String::new();
    let mut set = false;
    let mut distance = false;
    let mut depth = 0;
    let mut tokens = 0;
    while !input.trim_start().is_empty() {
        input = input.trim_start();
        tokens += 1;
        if tokens > 256 || depth > 32 {
            return Err(Error::Invalid("查询表达式过长或嵌套过深"));
        }
        let c = input.chars().next().unwrap();
        if !output.is_empty() {
            output.push(' ');
        }
        if c == '"' {
            let mut value = String::new();
            input = &input[1..];
            loop {
                let Some((word, rest)) = input.split_once('"') else {
                    return Ok(None);
                };
                value.push_str(word);
                if let Some(after) = rest.strip_prefix('"') {
                    value.push('"');
                    input = after;
                } else {
                    input = rest;
                    break;
                }
            }
            if input.trim_start().starts_with(':') || set {
                if !column(&value) {
                    return Ok(None);
                }
                output.push_str(&value);
            } else {
                output.push_str(&phrase(&value));
            }
            continue;
        }
        if matches!(c, '(' | ')' | '+' | '*' | '^' | ':' | '-' | '{' | '}' | ',') {
            match c {
                '(' => depth += 1,
                ')' => {
                    if depth == 0 {
                        return Ok(None);
                    }
                    depth -= 1;
                }
                '{' => set = true,
                '}' => set = false,
                ',' => distance = true,
                _ => (),
            }
            output.push(c);
            input = &input[1..];
            continue;
        }
        let len = input
            .find(|ch: char| ch.is_ascii() && !ch.is_ascii_alphanumeric() && ch != '_')
            .unwrap_or(input.len());
        if len == 0 {
            return Ok(None);
        }
        let word = &input[..len];
        input = &input[len..];
        let tail = input.trim_start();
        if set || tail.starts_with(':') {
            if !column(word) {
                return Ok(None);
            }
            output.push_str(word);
        } else if distance {
            if !word.parse::<u32>().is_ok_and(|n| n <= 100_000) {
                return Ok(None);
            }
            distance = false;
            output.push_str(word);
        } else if matches!(word, "AND" | "OR" | "NOT") || word == "NEAR" && tail.starts_with('(') {
            output.push_str(word);
        } else {
            output.push_str(&phrase(word));
        }
    }
    Ok((depth == 0 && !set && !output.is_empty()).then_some(output))
}
