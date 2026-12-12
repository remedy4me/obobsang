use crate::{Draft, Error, Result};
use rusqlite::{Connection, config::DbConfig, params};
use serde::Deserialize;
use serde_json::{Value, json};

// Native titles are literal IAL text, never Markdown. Lute decodes the
// newline marker before HTML references, exactly once.
fn entity(input: &str) -> Option<(char, usize)> {
    if let Some(number) = input.strip_prefix('#') {
        let (digits, radix) = match number.strip_prefix(['x', 'X']) {
            Some(hex) => (hex, 16),
            None => (number, 10),
        };
        let count = digits
            .bytes()
            .take_while(|c| {
                if radix == 16 {
                    c.is_ascii_hexdigit()
                } else {
                    c.is_ascii_digit()
                }
            })
            .count();
        if count == 0 {
            return None;
        }
        let end = input.len() - digits.len() + count;
        let n = u32::from_str_radix(&digits[..count], radix).unwrap_or(u32::MAX);
        let used = end + usize::from(input[end..].starts_with(';'));
        // Lute leaves a single decimal digit without a semicolon untouched.
        if used < 3 {
            return None;
        }
        let value = match n {
            0 => char::REPLACEMENT_CHARACTER,
            0x80..=0x9f => {
                web_atoms::C1_REPLACEMENTS[(n - 0x80) as usize].unwrap_or(n as u8 as char)
            }
            _ => char::from_u32(n).unwrap_or(char::REPLACEMENT_CHARACTER),
        };
        return Some((value, used));
    }
    let len = input.bytes().take(33).position(|v| v == b';')? + 1;
    // Lute's UnescapeString uses the first rune even for a pair entity.
    let &(first, _) = web_atoms::NAMED_ENTITIES.get(&input[..len])?;
    Some((char::from_u32(first)?, len))
}

pub(crate) fn decode_title(raw: &str) -> String {
    let unescaped = raw.replace("_esc_newline_", "\n");
    let mut input = unescaped.as_str();
    let mut text = String::with_capacity(input.len());
    while let Some((prefix, rest)) = input.split_once('&') {
        text.push_str(prefix);
        if let Some((value, n)) = entity(rest) {
            text.push(value);
            input = &rest[n..];
        } else {
            text.push('&');
            input = rest;
        }
    }
    text.push_str(input);
    text
}

fn encode_title(title: &str) -> String {
    title
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('{', "&#123;")
        .replace('}', "&#125;")
        // Protect the prefix too, in case the next character is a line break.
        .replace("_esc_newline", "&#95;esc_newline")
        .replace('\n', "_esc_newline_")
}

fn validate(node: &Value) -> Result<()> {
    // Go's JSON decoder matches struct fields case-insensitively.
    if node.as_object().is_some_and(|fields| {
        fields.keys().any(|key| {
            key.eq_ignore_ascii_case("DocumentTitle")
                || key.eq_ignore_ascii_case("TableCellRich")
                || (key != "Spec" && key.eq_ignore_ascii_case("Spec"))
        })
    }) || node["Properties"]["custom-sy-table-rich"] == "1"
    {
        return Err(Error::Invalid(
            "暂不支持富标题、富表格或版本字段有歧义的文档，已保留原文件",
        ));
    }
    if let Some(children) = node["Children"].as_array() {
        for child in children {
            validate(child)?;
        }
    }
    Ok(())
}

pub(crate) fn write_title(root: &mut Value, title: &str) -> Result<()> {
    validate(root)?;
    if !root["Properties"].is_null() && !root["Properties"].is_object() {
        return Err(Error::Invalid("文档属性无效"));
    }
    if !matches!(
        root["Spec"].as_str(),
        Some("2" | "3" | "4" | "5" | "6" | "7")
    ) {
        return Err(Error::Invalid("文档版本不支持编辑"));
    }
    let current = root["Properties"]["title"].as_str();
    if !current.is_some_and(|s| decode_title(s) == title) {
        root["Properties"]["title"] = json!(encode_title(title));
        if title.is_empty() {
            root["Properties"]["custom-sy-title-empty"] = json!("true");
        } else if let Some(properties) = root["Properties"].as_object_mut() {
            properties.remove("custom-sy-title-empty");
        }
    }
    // Older documents containing a slash remain readable; only the current
    // export or a new revision needs the upgraded spec. Never downgrade.
    if title.contains('/') && !matches!(root["Spec"].as_str(), Some("6" | "7")) {
        root["Spec"] = json!("6");
    }
    Ok(())
}

// Decode only pristine legacy imports whose title is demonstrably identical
// to the original escaped property. Never infer the meaning of user edits.
pub(crate) fn migrate_titles(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS migrations(name TEXT PRIMARY KEY) WITHOUT ROWID;",
    )?;
    if db.execute(
        "INSERT OR IGNORE INTO migrations(name) VALUES('plain-title-entities-v1')",
        [],
    )? == 0
    {
        return Ok(());
    }
    let mut q = db.prepare(
        "SELECT id,title FROM notes WHERE revision=1 AND source_id IS NOT NULL AND source IS NOT NULL
        AND (instr(title,'&') OR instr(title,'_esc_newline_')) AND structure=source
        AND title=json_extract(ltrim(source,char(65279)),'$.Properties.title')",
    )?;
    let mut rows = q.query([])?;
    let mut fixes = vec![];
    while let Some(row) = rows.next()? {
        let title: String = row.get(1)?;
        let decoded = decode_title(&title);
        if title != decoded {
            fixes.push((row.get::<_, i64>(0)?, decoded));
        }
    }
    if !fixes.is_empty() {
        // This runs inside Store::open's exclusive write transaction. Avoid
        // producing an edit, new history entry or timestamp during migration.
        let enabled = DbConfig::SQLITE_DBCONFIG_ENABLE_TRIGGER;
        let old = db.db_config(enabled)?;
        db.set_db_config(enabled, false)?;
        for (id, title) in fixes {
            db.execute("INSERT INTO search(search,rowid,title,body) SELECT 'delete',id,title,body FROM notes WHERE id=?",[id])?;
            db.execute("UPDATE notes SET title=? WHERE id=?", params![title, id])?;
            db.execute(
                "INSERT INTO search(rowid,title,body) SELECT id,title,body FROM notes WHERE id=?",
                [id],
            )?;
        }
        db.set_db_config(enabled, old)?;
    }
    Ok(())
}

#[derive(Deserialize)]
struct Header {
    #[serde(rename = "Spec", alias = "spec", alias = "SPEC")]
    _spec: String,
    #[serde(rename = "Properties")]
    _properties: Option<Title>,
    #[serde(rename = "Children")]
    _children: serde::de::IgnoredAny,
}
#[derive(Deserialize)]
struct Title {
    #[serde(rename = "title")]
    _title: Option<String>,
}

pub fn parse(raw: &str) -> Result<(String, Draft)> {
    let raw = raw.trim_start_matches('\u{feff}');
    // Derived deserialization rejects shadowed versions and titles before
    // serde_json::Value would retain only the last copy of a duplicate field.
    serde_json::from_str::<Header>(raw).map_err(|_| Error::Invalid("文档版本、标题或结构无效"))?;
    let root: Value = serde_json::from_str(raw)
        .map_err(|_| Error::Invalid("无法解析 .sy 文件，请检查文件是否损坏或加密"))?;
    let id = root["ID"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or(Error::Invalid("缺少文档 ID"))?;
    if root["Type"] != "NodeDocument"
        || !matches!(
            root["Spec"].as_str(),
            Some("2" | "3" | "4" | "5" | "6" | "7")
        )
        || !root["Children"].is_array()
    {
        return Err(Error::Invalid("仅支持未加密的思源 Spec 2 至 7 普通文档"));
    }
    validate(&root)?;
    let mut body = String::new();
    render(&root, &mut body);
    Ok((
        id.into(),
        Draft {
            title: root["Properties"]["title"]
                .as_str()
                .map(decode_title)
                .unwrap_or_else(|| id.into()),
            body: body.trim_end().into(),
        },
    ))
}

fn render(node: &Value, out: &mut String) {
    let kind = node["Type"].as_str().unwrap_or("");
    match kind {
        "NodeHeading" => {
            let level = node["HeadingLevel"].as_u64().unwrap_or(1).clamp(1, 6);
            out.push_str(&"#".repeat(level as usize));
            out.push(' ');
        }
        "NodeListItem" => out.push_str("- "),
        "NodeBlockquote" => out.push_str("> "),
        "NodeCodeBlock" => out.push_str("\n```\n"),
        "NodeSoftBreak" | "NodeHardBreak" => out.push('\n'),
        "NodeThematicBreak" => out.push_str("\n---\n"),
        "NodeTextMark" => out.push_str(
            node["TextMarkTextContent"]
                .as_str()
                .or(node["TextMarkInlineMathContent"].as_str())
                .unwrap_or(""),
        ),
        "NodeCodeBlockFenceOpenMarker"
        | "NodeCodeBlockFenceCloseMarker"
        | "NodeCodeBlockFenceInfoMarker" => return,
        _ => {
            if let Some(text) = node["Data"].as_str() {
                out.push_str(text)
            }
        }
    }
    if let Some(nodes) = node["Children"].as_array() {
        for child in nodes {
            render(child, out)
        }
    }
    match kind {
        "NodeCodeBlock" => out.push_str("\n```\n\n"),
        "NodeParagraph" | "NodeHeading" | "NodeTable" | "NodeCallout" => out.push_str("\n\n"),
        "NodeTableCell" => out.push('\t'),
        "NodeTableRow" => out.push('\n'),
        _ => (),
    }
}
