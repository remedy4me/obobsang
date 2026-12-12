pub(crate) mod date;
use crate::{Error, Result, Store, attributes, workspace::Resource};
use rusqlite::Connection;
use std::collections::BTreeMap;
const LIMIT: usize = 8 * 1024 * 1024;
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
        self.render_template_for(book, resource, None)
    }

    pub fn render_template_for(
        &self,
        book: i64,
        resource: i64,
        note: Option<i64>,
    ) -> Result<String> {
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
        let fields = note
            .map(|id| context(&self.0, book, id))
            .transpose()?
            .unwrap_or_default();
        let now = self
            .0
            .query_row("SELECT unixepoch('now')", [], |row| row.get(0))?;
        render(
            &self.0,
            source.strip_prefix('\u{feff}').unwrap_or(source),
            now,
            fields,
        )
    }
}

type Fields = BTreeMap<&'static str, String>;

// Read the selected document's existing identity. A preview must not generate
// a document ID, change an unstructured note, or open another notebook.
fn context(db: &Connection, book: i64, id: i64) -> Result<Fields> {
    let mut fields = Fields::new();
    let mut paths = Vec::new();
    let mut next = Some(id);
    let mut statement = db.prepare(
        "SELECT parent,title,coalesce(json_extract(ltrim(structure,char(65279)),'$.ID'),source_id),
        json_extract(ltrim(structure,char(65279)),'$.Properties.name'),
        json_extract(ltrim(structure,char(65279)),'$.Properties.alias')
        FROM notes WHERE book=?1 AND id=?2 AND trash=0",
    )?;
    while let Some(current) = next {
        if paths.len() > 128 {
            return Err(Error::Invalid("文档层级过深或存在循环"));
        }
        let (parent, title, doc, name, alias) = statement
            .query_row([book, current], |row| {
                Ok((
                    row.get::<_, Option<i64>>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, Option<String>>(3)?,
                    row.get::<_, Option<String>>(4)?,
                ))
            })
            .optional()?
            .ok_or(Error::Invalid("当前笔记本中找不到模板来源文档或父文档"))?;
        if paths.is_empty() {
            fields.insert(".title", title.clone());
            fields.insert(
                ".name",
                attributes::decode(name.as_deref().unwrap_or_default()),
            );
            fields.insert(
                ".alias",
                attributes::decode(alias.as_deref().unwrap_or_default()),
            );
            if let Some(value) = doc {
                fields.insert(".id", value.clone());
                fields.insert(".rootID", value);
            }
            if parent.is_none() {
                fields.insert(".parentID", String::new());
            }
        } else if paths.len() == 1
            && let Some(value) = doc
        {
            fields.insert(".parentID", value);
        }
        paths.push(title);
        next = parent;
    }
    paths.reverse();
    fields.insert(".hPath", format!("/{}", paths.join("/")));
    Ok(fields)
}

#[derive(Clone)]
enum Item {
    Time(i64),
    Text(String),
}
const UNSUPPORTED: Error = Error::Invalid("暂不支持此模板指令，未生成内容");
fn quoted(s: &str) -> Result<&str> {
    let value = s
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .ok_or(UNSUPPORTED)?;
    if value.contains(['"', '\\']) {
        return Err(UNSUPPORTED);
    }
    Ok(value)
}

fn evaluate(
    db: &Connection,
    expression: &str,
    now: i64,
    fields: &Fields,
    variables: &BTreeMap<String, Item>,
) -> Result<Item> {
    let mut value = None;
    for raw in expression.split('|') {
        let command = raw.trim();
        if command.is_empty() {
            return Err(UNSUPPORTED);
        }
        let (name, argument) = command
            .split_once(char::is_whitespace)
            .unwrap_or((command, ""));
        let mut arg = argument.trim();
        if value.is_none() {
            match name {
                "now" if arg.is_empty() => {
                    value = Some(Item::Time(now));
                    continue;
                }
                "parseTime" if !arg.is_empty() => {
                    let text = quoted(arg)?;
                    let layout = match text.len() {
                        8 => "20060102",
                        10 => "2006-01-02",
                        14 => "20060102150405",
                        19 => "2006-01-02 15:04:05",
                        _ => return Err(UNSUPPORTED),
                    };
                    value = Some(Item::Time(date::parse(db, layout, text)?));
                    continue;
                }
                "toDate" | "mustToDate" => {
                    let (layout, text) = arg.split_once("\" ").ok_or(UNSUPPORTED)?;
                    let layout = layout.strip_prefix('"').ok_or(UNSUPPORTED)?;
                    value = Some(Item::Time(date::parse(db, layout, quoted(text.trim())?)?));
                    continue;
                }
                field if field.starts_with('.') && arg.is_empty() => {
                    if !matches!(
                        field,
                        ".title" | ".id" | ".rootID" | ".alias" | ".name" | ".hPath" | ".parentID"
                    ) {
                        return Err(UNSUPPORTED);
                    }
                    value = Some(Item::Text(
                        fields
                            .get(field)
                            .ok_or(Error::Invalid("模板需要当前文档或父文档的原生信息"))?
                            .clone(),
                    ));
                    continue;
                }
                var if var.starts_with('$') && arg.is_empty() => {
                    value = Some(variables.get(var).ok_or(UNSUPPORTED)?.clone());
                    continue;
                }
                _ => {
                    let prefix = arg.strip_suffix("now").ok_or(UNSUPPORTED)?;
                    if !prefix.is_empty() && !prefix.ends_with(char::is_whitespace) {
                        return Err(UNSUPPORTED);
                    }
                    arg = prefix.trim_end();
                    value = Some(Item::Time(now));
                }
            }
        }
        let Some(Item::Time(stamp)) = value else {
            return Err(UNSUPPORTED);
        };
        value = Some(match name {
            "date" => Item::Text(date::Calendar::at(db, stamp)?.format(quoted(arg)?)?),
            "htmlDate" if arg.is_empty() => {
                Item::Text(date::Calendar::at(db, stamp)?.format("2006-01-02")?)
            }
            "unixEpoch" if arg.is_empty() => Item::Text(stamp.to_string()),
            "dateModify" | "date_modify" | "mustDateModify" | "must_date_modify" => {
                Item::Time(date::shift(stamp, quoted(arg)?)?)
            }
            "ISOWeekDate" => Item::Time(date::iso_date(db, stamp, arg)?),
            "Weekday" | "WeekdayCN" | "WeekdayCN2" | "ISOWeek" | "ISOYear" | "ISOMonth"
                if arg.is_empty() =>
            {
                let stamp = if name == "ISOMonth" {
                    date::iso_date(db, stamp, "4")?
                } else {
                    stamp
                };
                Item::Text(date::Calendar::at(db, stamp)?.field(name)?)
            }
            _ => return Err(UNSUPPORTED),
        });
    }
    value.ok_or(UNSUPPORTED)
}

fn render(db: &Connection, mut input: &str, now: i64, fields: Fields) -> Result<String> {
    let mut output = String::with_capacity(input.len());
    let mut variables = BTreeMap::new();
    let mut variable_bytes = 0;
    let mut count = 0;
    while let Some((literal, tail)) = input.split_once(".action{") {
        count += 1;
        if count > 8192 {
            return Err(Error::Invalid("模板指令过多"));
        }
        let (mut expr, rest) = tail
            .split_once('}')
            .ok_or(Error::Invalid("模板指令缺少结束符"))?;
        if expr.len() > 4096 {
            return Err(UNSUPPORTED);
        }
        let trim = |c: char| matches!(c, ' ' | '\t' | '\n' | '\r');
        if let Some(body) = expr.strip_prefix('-').filter(|s| s.starts_with(trim)) {
            output.push_str(literal.trim_end_matches(trim));
            expr = body;
        } else {
            output.push_str(literal)
        }
        if let Some(body) = expr.strip_suffix('-').filter(|s| s.ends_with(trim)) {
            input = rest.trim_start_matches(trim);
            expr = body;
        } else {
            input = rest
        }
        if let Some((name, rhs)) = expr.split_once(":=") {
            let name = name.trim();
            let key = name.strip_prefix('$').ok_or(UNSUPPORTED)?;
            if key.is_empty() || !key.chars().all(|c| c == '_' || c.is_alphanumeric()) {
                return Err(UNSUPPORTED);
            }
            let value = evaluate(db, rhs, now, &fields, &variables)?;
            if let Item::Text(text) = &value {
                variable_bytes += text.len()
            }
            if variable_bytes > LIMIT {
                return Err(Error::Invalid("模板变量超过 8 MiB"));
            }
            variables.insert(name.to_owned(), value);
        } else {
            let Item::Text(text) = evaluate(db, expr, now, &fields, &variables)? else {
                return Err(Error::Invalid("请显式指定模板日期输出格式"));
            };
            if output.len() + text.len() > LIMIT {
                return Err(Error::Invalid("模板输出超过 8 MiB"));
            }
            output.push_str(&text);
        }
    }
    if output.len() + input.len() > LIMIT {
        return Err(Error::Invalid("模板输出超过 8 MiB"));
    }
    output.push_str(input);
    Ok(output)
}

#[test]
fn date_tokens_use_one_local_timestamp() {
    let db = Connection::open_in_memory().unwrap();
    let now = date::parse(&db, "20060102150405", "20240229133456").unwrap();
    let source = r#".action{now | date "2006年01月02日"} .action{ now| date "15:04:05" } .action{date "Mon Jan 2, 06 3:04pm" now}"#;
    assert_eq!(
        render(&db, source, now, Fields::new()).unwrap(),
        "2024年02月29日 13:34:56 Thu Feb 29, 24 1:34pm"
    );
}
