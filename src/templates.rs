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
        // Bind template bytes, document ancestry and any requested stats
        // to one snapshot even if another window edits the document.
        let tx = self.0.unchecked_transaction()?;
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
        let source = source(&bytes)?;
        let fields = note
            .map(|id| context(&self.0, book, id))
            .transpose()?
            .unwrap_or_default();
        let now = self
            .0
            .query_row("SELECT unixepoch('now')", [], |row| row.get(0))?;
        let output = render(&tx, source, now, fields)?;
        tx.commit()?;
        Ok(output)
    }
}

#[derive(Default)]
struct Fields {
    values: BTreeMap<&'static str, String>,
    current: Option<(i64, i64)>,
}

// Read the selected document's existing identity. A preview must not generate
// a document ID, change an unstructured note, or open another notebook.
fn context(db: &Connection, book: i64, id: i64) -> Result<Fields> {
    let mut fields = BTreeMap::new();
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
    Ok(Fields {
        values: fields,
        current: Some((book, id)),
    })
}

mod builtins;
pub(crate) mod daily;
pub(crate) mod formula;
mod grammar;
mod render;

const UNSUPPORTED: Error = Error::Invalid("模板指令或参数不受支持，未生成内容");
const TOO_LARGE: Error = Error::Invalid("模板超出安全计算或输出限制，未生成内容");

fn render(db: &Connection, input: &str, now: i64, fields: Fields) -> Result<String> {
    render::expand(db, input, now, fields, false)
}

pub(crate) fn daily_body(
    db: &Connection,
    book: i64,
    note: i64,
    path: &str,
    now: i64,
) -> Result<String> {
    let path = path.trim();
    let relative = path.strip_prefix('/').unwrap_or(path);
    if relative.len() > 4096
        || relative.contains(['\\', ':'])
        || relative.chars().any(char::is_control)
        || relative
            .split('/')
            .any(|part| part.is_empty() || part.starts_with('.'))
    {
        return Err(Error::Invalid("日记正文模板路径无效"));
    }
    let bytes: Vec<u8> = db
        .query_row(
            &format!("SELECT r.data {TEMPLATES} AND r.path=?2 AND length(r.data)<=8388608"),
            (book, format!("templates/{relative}")),
            |row| row.get(0),
        )
        .optional()?
        .ok_or(Error::Invalid("日记正文模板不存在或超过 8 MiB"))?;
    render(db, source(&bytes)?, now, context(db, book, note)?)
}

fn source(bytes: &[u8]) -> Result<&str> {
    let source = std::str::from_utf8(bytes).map_err(|_| Error::Invalid("模板必须为 UTF-8 文本"))?;
    if source.contains('\0') {
        return Err(Error::Invalid("模板包含空字符"));
    }
    Ok(source.strip_prefix('\u{feff}').unwrap_or(source))
}

#[test]
fn date_tokens_use_one_local_timestamp() {
    let db = Connection::open_in_memory().unwrap();
    let now = date::parse(&db, "20060102150405", "20240229133456").unwrap();
    let source = r#".action{now | date "2006年01月02日"} .action{ now| date "15:04:05" } .action{date "Mon Jan 2, 06 3:04pm" now}"#;
    assert_eq!(
        render(&db, source, now, Fields::default()).unwrap(),
        "2024年02月29日 13:34:56 Thu Feb 29, 24 1:34pm"
    );
}
