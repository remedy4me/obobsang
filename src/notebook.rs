//! Notebook names live in both the local selector and the configuration
//! consumed by SiYuan. Commit both together and never rewrite source data.
use crate::{Error, Result, Store, blocks};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde_json::{json, value::RawValue};
use std::collections::BTreeMap;

const BAD_CONF: Error = Error::Invalid("笔记本配置无效，未修改副本");
const DUPLICATE: Error = Error::Invalid("笔记本名称已存在");

fn checked_name(name: &str) -> Result<&str> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 512 || name.contains(char::is_control) {
        return Err(Error::Invalid("请输入 1 到 512 字的单行笔记本名称"));
    }
    Ok(name)
}

// SiYuan uses kernel language entry 16 for an empty document title.
pub(crate) fn project_name(title: &str) -> &str {
    if title.is_empty() {
        "未命名文档"
    } else {
        title
    }
}

pub(crate) fn fresh_folder(db: &Connection) -> Result<String> {
    let stamp = blocks::stamp(db)?;
    let mut used = db.prepare(
        "SELECT 1 FROM main.books WHERE source_path=?1
         UNION ALL SELECT 1 FROM main.notes WHERE source_id=?1
         UNION ALL SELECT 1 FROM source_blocks WHERE block=?1 LIMIT 1",
    )?;
    for _ in 0..8 {
        let id = blocks::new_id(db, &stamp)?;
        if !used.exists([&id])? {
            return Ok(id);
        }
    }
    Err(Error::Invalid("生成笔记本 ID 失败"))
}

// Append after existing books without renumbering imported configurations.
fn next_sort(db: &Connection, workspace: i64) -> Result<i64> {
    let mut stmt = db.prepare(
        "SELECT json_extract(CAST(coalesce(r.edited,r.data) AS TEXT),'$.sort')
         FROM main.books b LEFT JOIN resources r ON r.workspace=b.workspace
          AND r.path=b.source_path||'/.siyuan/conf.json' WHERE b.workspace=?",
    )?;
    let mut rows = stmt.query([workspace])?;
    let mut highest = None;
    while let Some(row) = rows.next()? {
        let sort = row
            .get::<_, Option<i64>>(0)
            .map_err(|_| BAD_CONF)?
            .unwrap_or(0);
        highest = Some(highest.unwrap_or(0).max(sort));
    }
    highest
        .ok_or(Error::Invalid("找不到导入的工作空间"))?
        .checked_add(1)
        .ok_or(Error::Invalid("笔记本排序超出范围"))
}

pub(crate) fn new_config(name: &str, sort: i64) -> Vec<u8> {
    json!({
        "name":name, "sort":sort, "icon":"", "closed":false, "sortMode":15,
        "encrypted":false, "boxCrypt":null,
        "refCreateSaveBox":"", "refCreateSavePath":"", "docCreateSaveBox":"",
        "docCreateSavePath":"", "docCreateTemplatePath":"", "dailyNoteTemplatePath":"",
        "dailyNoteSavePath":r#"/daily note/{{now | date "2006/01"}}/{{now | date "2006-01-02"}}"#
    })
    .to_string()
    .into_bytes()
}

pub(crate) fn replace_field(
    raw: &str,
    field: &str,
    encoded: &str,
) -> Result<(Option<String>, Vec<u8>)> {
    crate::unique_json::check(raw).map_err(|_| BAD_CONF)?;
    let fields: BTreeMap<String, &RawValue> = serde_json::from_str(raw).map_err(|_| BAD_CONF)?;
    if fields
        .get("encrypted")
        .is_some_and(|v| !matches!(v.get(), "false" | "null"))
        || fields.get("boxCrypt").is_some_and(|v| v.get() != "null")
        || fields.keys().any(|key| {
            ["name", "encrypted", "boxCrypt", field]
                .iter()
                .any(|&known| key != known && key.eq_ignore_ascii_case(known))
        })
    {
        return Err(BAD_CONF);
    }

    let mut out = raw.to_owned();
    let previous = if let Some(old) = fields.get(field) {
        // RawValue is a borrowed slice of raw. Replacing that one token
        // preserves unknown extensions, numeric precision and whitespace.
        let token = old.get();
        if !match field {
            "name" | "icon" => token.starts_with('"'),
            "closed" => matches!(token, "true" | "false"),
            "sort" => token.parse::<i64>().is_ok(),
            _ => false,
        } {
            return Err(BAD_CONF);
        }
        let start = token.as_ptr().addr() - raw.as_ptr().addr();
        out.replace_range(start..start + token.len(), encoded);
        if field == "name" {
            Some(serde_json::from_str::<String>(token).map_err(|_| BAD_CONF)?)
        } else {
            None
        }
    } else {
        let pos = raw.rfind('}').ok_or(BAD_CONF)?;
        let comma = if fields.is_empty() { "" } else { "," };
        out.insert_str(pos, &format!(r#"{comma}"{field}":{encoded}"#));
        None
    };
    if out.len() > 16 * 1024 * 1024 {
        return Err(Error::Invalid("笔记本配置超过 16 MiB"));
    }
    Ok((previous, out.into_bytes()))
}

pub(crate) fn document_book(db: &Connection, id: i64) -> Result<Option<i64>> {
    let sql = concat!(
        "SELECT n.book FROM notes n JOIN books b ON b.id=n.book WHERE n.id=? AND n.trash=0 AND ",
        include_str!("notebook_document.sql")
    );
    Ok(db
        .prepare_cached(sql)?
        .query_row([id], |r| r.get(0))
        .optional()?)
}

// Call only under the transaction writing the corresponding note revision.
fn set_name(
    db: &Connection,
    book: i64,
    workspace: Option<i64>,
    folder: &str,
    name: &str,
) -> Result<Option<String>> {
    if db.execute(
        "UPDATE OR IGNORE main.books SET name=? WHERE id=?",
        params![name, book],
    )? == 0
    {
        return Err(DUPLICATE);
    }
    if let Some(workspace) = workspace {
        let (id, bytes): (i64, Vec<u8>) = db
            .query_row(
                "SELECT id,coalesce(edited,data) FROM resources WHERE workspace=? AND path=?",
                params![workspace, format!("{folder}/.siyuan/conf.json")],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?
            .ok_or(BAD_CONF)?;
        let (previous, updated) = replace_field(
            std::str::from_utf8(&bytes).map_err(|_| BAD_CONF)?,
            "name",
            &serde_json::to_string(name).map_err(|_| BAD_CONF)?,
        )?;
        if db.execute(
            "UPDATE resources SET edited=nullif(?1,data),revision=revision+1 WHERE id=?2",
            params![updated, id],
        )? != 1
        {
            return Err(BAD_CONF);
        }
        return Ok(previous.filter(|s| !s.trim().is_empty()));
    }
    Ok(None)
}

impl Store {
    pub(crate) fn sync_notebook_title(
        &self,
        id: i64,
        revision: i64,
        title: &str,
        root: &mut serde_json::Value,
    ) -> Result<()> {
        let Some(book) = document_book(&self.0, id)? else {
            return Ok(());
        };
        let (folder, workspace, old, current): (String, Option<i64>, String, i64) =
            self.0.query_row(
                "SELECT b.source_path,b.workspace,n.title,n.revision
                 FROM books b JOIN notes n ON b.id=n.book WHERE n.id=?",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )?;
        if current != revision {
            return Err(Error::Conflict);
        }
        if root["ID"] != folder || root["Properties"]["custom-hidden"] != "true" {
            return Err(Error::Invalid("笔记本文档历史标记与当前笔记本不一致"));
        }
        let name = project_name(title);
        if name.trim_matches(' ').is_empty() {
            return Err(Error::Invalid("笔记本名称不能仅包含空格"));
        }
        // A locally disambiguated label may have a numeric suffix. A
        // formatting-only edit should preserve this label and the raw name.
        if old != title {
            set_name(&self.0, book, workspace, &folder, name)?;
        }
        root["Properties"]["custom-sy-notebook-title-source"] = json!("document");
        Ok(())
    }

    pub fn add_book(&self, name: &str) -> Result<i64> {
        self.insert_book(None, name)
    }

    pub fn add_workspace_book(&self, workspace: i64, name: &str) -> Result<i64> {
        self.insert_book(Some(workspace), name)
    }

    fn insert_book(&self, workspace: Option<i64>, name: &str) -> Result<i64> {
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        let id = Self::insert_book_in(&tx, workspace, name)?;
        tx.commit()?;
        Ok(id)
    }

    pub(crate) fn insert_book_in(
        tx: &Transaction<'_>,
        workspace: Option<i64>,
        name: &str,
    ) -> Result<i64> {
        let name = checked_name(name)?;
        let folder = fresh_folder(tx)?;
        let sort = workspace.map(|id| next_sort(tx, id)).transpose()?;
        if tx.execute(
            "INSERT INTO main.books(name,workspace,source_path) VALUES(?,?,?) ON CONFLICT(name) DO NOTHING",
            params![name, workspace, folder],
        )? == 0 {
            return Err(DUPLICATE);
        }
        let id = tx.last_insert_rowid();
        if let Some(sort) = sort {
            // Empty data marks a configuration absent from the first snapshot.
            if tx.execute(
                "INSERT INTO resources(workspace,path,data,edited) VALUES(?,?,x'',?)",
                params![
                    workspace,
                    format!("{folder}/.siyuan/conf.json"),
                    new_config(name, sort)
                ],
            )? != 1
            {
                return Err(BAD_CONF);
            }
        }
        // A tie appends a new local book after existing books (ID ascending).
        let position = match sort {
            Some(n)=>n,
            None=>tx.query_row(
                "SELECT coalesce(max(f.sort),0) FROM book_flags f JOIN main.books b ON b.id=f.book WHERE b.workspace IS NULL",
                [],|r|r.get::<_,i64>(0))?,
        };
        tx.execute(
            "INSERT INTO book_flags(book,closed,sort) VALUES(?,0,?)",
            (id, position),
        )?;
        Ok(id)
    }

    /// The optional return value is the local note ID whose title also changed.
    pub fn rename_book(&self, book: i64, expected: &str, name: &str) -> Result<Option<i64>> {
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        let changed = self.rename_book_in(&tx, book, expected, name)?;
        tx.commit()?;
        Ok(changed)
    }
    pub(crate) fn rename_book_in(
        &self,
        tx: &Transaction<'_>,
        book: i64,
        expected: &str,
        name: &str,
    ) -> Result<Option<i64>> {
        let name = checked_name(name)?;
        let (current, workspace, folder): (String, Option<i64>, String) = tx
            .query_row(
                "SELECT name,workspace,source_path FROM books WHERE id=?",
                [book],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?
            .ok_or(Error::Invalid("找不到笔记本"))?;
        if current != expected {
            return Err(Error::Conflict);
        }
        if current == name {
            return Ok(None);
        }
        let previous = set_name(tx, book, workspace, &folder, name)?;
        // Compare against the physical name. The selector can show a suffix
        // such as " (2)" when a different import already owns the name.
        let expected = previous.as_deref().unwrap_or(expected);
        // The same-ID root, when present, is the notebook document. Take
        // its latest body under the same write lock as the configuration.
        // Never rename an unrelated document or discard a rich title.
        self.rename_notebook_document(book, workspace, &folder, expected, name)
    }

    fn rename_notebook_document(
        &self,
        book: i64,
        workspace: Option<i64>,
        folder: &str,
        expected: &str,
        name: &str,
    ) -> Result<Option<i64>> {
        let mut stmt = self.0.prepare(
            "SELECT n.id,n.book=?1 AND n.parent IS NULL AND n.trash=0
                        AND (n.title=?2 OR (n.title='' AND ?2=?5) OR n.title=?6)
                        AND coalesce(json_extract(ltrim(n.structure,char(65279)),'$.Properties.custom-hidden')='true',0)
             FROM main.notes n JOIN main.books b ON n.book=b.id
             WHERE n.id IN (SELECT id FROM main.notes WHERE source_id=?3
                            UNION SELECT note FROM source_blocks WHERE block=?3)
               AND b.workspace IS ?4
               AND (n.source_id=?3 OR json_extract(ltrim(n.structure,char(65279)),'$.ID')=?3)
             LIMIT 2",
        )?;
        let matches = stmt
            .query_map(
                params![
                    book,
                    expected,
                    folder,
                    workspace,
                    project_name(""),
                    expected.trim()
                ],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, bool>(1)?)),
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let id = match matches.as_slice() {
            [] => return Ok(None),
            [(id, true)] => *id,
            _ => {
                return Err(Error::Invalid(
                    "同 ID 文档不在根目录、缺少隐藏标记、已删除或标题不一致，未改名",
                ));
            }
        };
        let doc = self.get(id)?;
        let mut root = self.document(id, doc.revision)?;
        crate::siyuan::write_title(&mut root, name)?;
        root["Properties"]["custom-sy-notebook-title-source"] = json!("document");
        blocks::touch(&mut root, &blocks::stamp(&self.0)?)?;
        self.write_revision(
            id,
            doc.revision,
            crate::Draft {
                title: name.to_owned(),
                body: doc.body,
            },
            Some(root.to_string()),
        )?;
        Ok(Some(id))
    }
}

// Independent notebooks have no imported conf.json resource. The local
// override is created lazily on an explicit icon edit only.
pub(crate) fn local_icon(db: &Connection, book: i64) -> Result<String> {
    if !db.table_exists(None, "renderer_book_icons")? {
        return Ok(String::new());
    }
    Ok(db
        .query_row(
            "SELECT icon FROM renderer_book_icons WHERE book=?",
            [book],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or_default())
}
