use crate::{Error, Result, Store, blocks, workspace::Resource};
use rusqlite::OptionalExtension;

// Only expose workspace templates, never notebook attachments or arbitrary paths.
// Both listing and rendering apply the same visibility and workspace checks.
const TEMPLATES: &str = "FROM resources r JOIN books b ON b.workspace=r.workspace
 WHERE b.id=?1 AND r.path GLOB 'templates/*.[mM][dD]'
 AND r.path NOT GLOB '*/.*' AND r.path NOT GLOB '*/README.md'";

impl Store {
    pub fn templates(&self, book: i64) -> Result<Vec<Resource>> {
        let mut stmt = self.0.prepare(&format!(
            "SELECT r.id,r.path,length(r.data) {TEMPLATES} ORDER BY r.path"
        ))?;
        Ok(stmt
            .query_map([book], |row| {
                Ok(Resource {
                    id: row.get(0)?,
                    path: row.get(1)?,
                    bytes: row.get(2)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn render_template(&self, book: i64, resource: i64) -> Result<String> {
        // Match the 8 MiB source limit in kernel/model/template_manage.go.
        let bytes: Vec<u8> = self
            .0
            .query_row(
                &format!("SELECT r.data {TEMPLATES} AND r.id=?2 AND length(r.data)<=8388608"),
                [book, resource],
                |row| row.get(0),
            )
            .optional()?
            .ok_or(Error::Invalid("模板不可用或超过 8 MiB"))?;
        let source =
            std::str::from_utf8(&bytes).map_err(|_| Error::Invalid("模板必须为 UTF-8 文本"))?;
        if source.contains('\0') {
            return Err(Error::Invalid("模板包含空字符"));
        }
        render(
            source.strip_prefix('\u{feff}').unwrap_or(source),
            &blocks::stamp(&self.0)?,
        )
    }
}

// Unlike a general Go template interpreter, this parser only substitutes a
// fixed set of date tokens. No dynamic evaluation, SQL, HTTP or file access.
fn render(mut input: &str, now: &str) -> Result<String> {
    let mut output = String::with_capacity(input.len());
    while let Some((literal, tail)) = input.split_once(".action{") {
        output.push_str(literal);
        let (expression, rest) = tail
            .split_once('}')
            .ok_or(Error::Invalid("模板指令缺少结束符"))?;
        let unsupported = || Error::Invalid("目前只支持 now | date 日期模板");
        let (left, right) = expression.split_once('|').ok_or_else(unsupported)?;
        let (function, quoted) = right
            .trim()
            .split_once(char::is_whitespace)
            .ok_or_else(unsupported)?;
        if left.trim() != "now" || function != "date" {
            return Err(unsupported());
        }
        let mut format = quoted
            .trim()
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .ok_or_else(unsupported)?;
        while !format.is_empty() {
            let (width, digits) = if format.starts_with("2006") {
                (4, &now[..4])
            } else if format.starts_with("01") {
                (2, &now[4..6])
            } else if format.starts_with("02") {
                (2, &now[6..8])
            } else if format.starts_with("15") {
                (2, &now[8..10])
            } else if format.starts_with("04") {
                (2, &now[10..12])
            } else if format.starts_with("05") {
                (2, &now[12..14])
            } else {
                let separator = format.chars().next().ok_or_else(unsupported)?;
                if !" -_/:.T年月日时分秒".contains(separator) {
                    return Err(Error::Invalid("暂不支持这种模板日期格式"));
                }
                output.push(separator);
                format = &format[separator.len_utf8()..];
                continue;
            };
            output.push_str(digits);
            format = &format[width..];
        }
        input = rest;
    }
    output.push_str(input);
    Ok(output)
}

#[test]
fn date_tokens_use_one_local_timestamp() {
    let source = r#".action{now | date "2006年01月02日"} .action{ now| date "15:04:05" }"#;
    assert_eq!(
        render(source, "20240229133456").unwrap(),
        "2024年02月29日 13:34:56"
    );
}
