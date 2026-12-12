//! SiYuan identifies a notebook document by a hidden root with the same
//! native ID as the notebook. The separate metadata file is not proof of
//! ownership: never convert an ordinary document into a notebook document.
use crate::{Error, Result, Store, api, notebook, siyuan};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde_json::{Value, json};
use std::sync::LazyLock;

const CONFLICT: Error =
    Error::Invalid("笔记本 ID 已被占用，或同 ID 文档不在根目录、已删除或缺少隐藏标记");
const BAD_META: Error = Error::Invalid("笔记本文档元数据无效或与笔记本 ID 不匹配");
const BAD_CONFIG: Error = Error::Invalid("笔记本配置无效、已关闭或已加密");

fn metadata(folder: &str) -> Vec<u8> {
    // The folder has already passed the native node ID pattern.
    format!("{{\n  \"spec\": 1,\n  \"boxDocID\": \"{folder}\"\n}}").into_bytes()
}

pub(crate) fn local_metadata(db: &Connection, book: i64, folder: &str) -> Result<Option<Vec<u8>>> {
    if !api::valid(folder) {
        return Ok(None);
    }
    let hidden = db
        .prepare_cached(
            "SELECT 1 FROM source_blocks s JOIN main.notes n ON n.id=s.note
         WHERE s.block=?1 AND n.book=?2 AND n.parent IS NULL AND n.trash=0
         AND json_extract(ltrim(n.structure,char(65279)),'$.ID')=?1
         AND json_extract(ltrim(n.structure,char(65279)),'$.Properties.custom-hidden')='true'",
        )?
        .exists((folder, book))?;
    Ok(hidden.then(|| metadata(folder)))
}

fn settings(db: &Connection, workspace: i64, path: &str, known: &[&str]) -> Result<Option<Value>> {
    let bytes: Option<Vec<u8>> = db
        .query_row(
            "SELECT coalesce(edited,data) FROM resources WHERE workspace=? AND path=?",
            (workspace, path),
            |r| r.get(0),
        )
        .optional()?;
    let Some(bytes) = bytes else { return Ok(None) };
    let raw = std::str::from_utf8(&bytes).map_err(|_| BAD_META)?;
    crate::unique_json::check(raw).map_err(|_| BAD_META)?;
    let value: Value = serde_json::from_str(raw).map_err(|_| BAD_META)?;
    if value
        .as_object()
        .ok_or(BAD_META)?
        .keys()
        .any(|k| known.iter().any(|&f| k != f && k.eq_ignore_ascii_case(f)))
    {
        return Err(BAD_META);
    }
    Ok(Some(value))
}

fn configuration(db: &Connection, workspace: i64, folder: &str) -> Result<Value> {
    let config = settings(
        db,
        workspace,
        &format!("{folder}/.siyuan/conf.json"),
        &["name", "icon", "closed", "encrypted", "boxCrypt"],
    )
    .map_err(|_| BAD_CONFIG)?
    .ok_or(BAD_CONFIG)?;
    if !matches!(config["closed"], Value::Null | Value::Bool(false))
        || !matches!(config["encrypted"], Value::Null | Value::Bool(false))
        || !config["boxCrypt"].is_null()
    {
        return Err(BAD_CONFIG);
    }
    for field in ["name", "icon"] {
        if !config[field].is_null()
            && config[field]
                .as_str()
                .is_none_or(|value| value.contains('\0'))
        {
            return Err(BAD_CONFIG);
        }
    }
    Ok(config)
}

fn ensure_metadata(db: &Connection, workspace: i64, folder: &str) -> Result<()> {
    let path = format!("{folder}/.siyuan/boxDoc.json");
    if let Some(meta) = settings(db, workspace, &path, &["spec", "boxDocID"])? {
        if meta["spec"] != 1 || meta["boxDocID"] != folder {
            return Err(BAD_META);
        }
    } else if db.execute(
        "INSERT INTO resources(workspace,path,data,edited) VALUES(?,?,x'',?)",
        params![workspace, path, metadata(folder)],
    )? != 1
    {
        return Err(BAD_META);
    }
    Ok(())
}

pub(crate) fn existing(db: &Connection, book: i64, folder: &str) -> Result<Option<i64>> {
    // Trashed and nested blocks reserve their IDs too. The block index is
    // unique per note, so check for a second occurrence inside a matched tree.
    let mut query = db.prepare(
        "SELECT n.id, coalesce(n.book=?1 AND n.parent IS NULL AND n.trash=0
            AND json_extract(ltrim(n.structure,char(65279)),'$.ID')=?2
            AND json_extract(ltrim(n.structure,char(65279)),'$.Type')='NodeDocument'
            AND json_extract(ltrim(n.structure,char(65279)),'$.Properties.custom-hidden')='true'
            AND coalesce(json_extract(ltrim(n.structure,char(65279)),'$.Properties.id'),?2)=?2
            AND (SELECT count(*) FROM json_tree(ltrim(n.structure,char(65279)))
                WHERE key='ID' AND value=?2)=1,0)
         FROM main.notes n WHERE n.id IN (
            SELECT id FROM main.notes WHERE source_id=?2
            UNION SELECT note FROM source_blocks WHERE block=?2
         ) LIMIT 2",
    )?;
    let mut rows = query.query((book, folder))?;
    let Some(row) = rows.next()? else {
        return Ok(None);
    };
    let note: i64 = row.get(0)?;
    if !row.get::<_, bool>(1)? || rows.next()?.is_some() {
        return Err(CONFLICT);
    }
    Ok(Some(note))
}

fn create(db: &Connection, book: i64, folder: &str, name: &str, icon: &str) -> Result<i64> {
    // normalizeTitleText keeps emoji joiners and full-width spaces.
    static INVISIBLE: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"[^\p{L}\p{M}\p{N}\p{P}\p{S} \u{3000}\u{200d}]").unwrap()
    });
    let normalized = name.replace('\u{a0}', " ");
    let normalized = INVISIBLE.replace_all(&normalized, "");
    let title = notebook::project_name(normalized.trim());
    if title.len() > 4096 {
        return Err(Error::Invalid("无效的笔记本文档标题"));
    }
    let child = notebook::fresh_folder(db)?;
    let mut root = json!({
        "ID":folder,"Type":"NodeDocument","Spec":"2",
        "Properties":{"id":folder,"type":"doc","updated":&folder[..14],"custom-hidden":"true"},
        "Children":[{"ID":child,"Type":"NodeParagraph","Properties":{"id":child,"updated":&child[..14]}}]
    });
    if !icon.is_empty() {
        root["Properties"]["icon"] = json!(icon);
    }
    siyuan::write_title(&mut root, title)?;
    let raw = root.to_string();
    siyuan::check_size(raw.len())?;
    // Assign structure via UPDATE so index_structure sees both IDs, without
    // forging an imported source, touching history or incrementing revision.
    let note: i64 = db.query_row(
        "INSERT INTO main.notes(book,title,body) VALUES(?,?,'') RETURNING id",
        (book, title),
        |r| r.get(0),
    )?;
    if db.execute("UPDATE main.notes SET structure=? WHERE id=?", (raw, note))? != 1 {
        return Err(Error::Conflict);
    }
    Ok(note)
}

impl Store {
    pub fn ensure_notebook_document(&self, book: i64) -> Result<i64> {
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        let (workspace, folder, name): (Option<i64>, String, String) = tx
            .query_row(
                "SELECT workspace,source_path,name FROM books WHERE id=?",
                [book],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?
            .ok_or(Error::Invalid("找不到笔记本"))?;
        if !api::valid(&folder) {
            return Err(Error::Invalid("笔记本 ID 不符合思源原生格式"));
        }
        if tx
            .prepare("SELECT 1 FROM main.books WHERE source_path=? AND id<>?")?
            .exists((&folder, book))?
        {
            return Err(Error::Invalid("存在重复笔记本 ID"));
        }
        let config = workspace
            .map(|w| configuration(&tx, w, &folder))
            .transpose()?
            .unwrap_or_default();
        // The local notebook selector disambiguates imported names with
        // suffixes. Those suffixes are not part of the native notebook title.
        let title = config["name"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&name);
        let local_icon = notebook::local_icon(&tx, book)?;
        let icon = config["icon"].as_str().unwrap_or(&local_icon);
        let note = match existing(&tx, book, &folder)? {
            Some(row) => row,
            None => create(&tx, book, &folder, title, icon)?,
        };
        if let Some(workspace) = workspace {
            ensure_metadata(&tx, workspace, &folder)?;
        }
        tx.commit()?;
        Ok(note)
    }
}
