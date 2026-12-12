//! Transfer a single notebook or a document tree in the native .sy.zip format.
mod archive;
mod export;
use crate::{Error, Result, Store, api, notebook, workspace};
use serde_json::Value;
use std::{collections::HashSet, fs, path::Path};

const INVALID: Error = Error::Invalid("压缩包中的笔记本元数据或文档格式无效");
const COLLISION: Error =
    Error::Invalid("检测到重复的文档、块或笔记本 ID。请检查源文件或在独立资料库中导入");

fn object(bytes: &[u8]) -> Result<Value> {
    let raw = std::str::from_utf8(bytes).map_err(|_| INVALID)?;
    crate::unique_json::check(raw)?;
    serde_json::from_str::<Value>(raw.trim_start_matches('\u{feff}'))
        .ok()
        .filter(|v| v.is_object())
        .ok_or(INVALID)
}

fn ids<'a>(node: &'a Value, seen: &mut HashSet<&'a str>) -> Result<()> {
    if let Some(id) = node.get("ID") {
        let id = id.as_str().filter(|s| api::valid(s)).ok_or(INVALID)?;
        if !seen.insert(id) {
            return Err(COLLISION);
        }
        if node["Properties"].get("id").is_some_and(|v| v != id) {
            return Err(INVALID);
        }
    }
    if let Some(children) = node["Children"].as_array() {
        for child in children {
            ids(child, seen)?
        }
    }
    Ok(())
}

impl Store {
    /// Import into a new, isolated workspace. Unlike native import, preserve
    /// identity and reject collisions rather than rewriting opaque references.
    pub fn import_sy_package(&mut self, path: &Path) -> Result<workspace::Report> {
        if !path.is_absolute() {
            return Err(Error::Invalid("请指定思源 .sy.zip 包的绝对路径"));
        }
        let tmp = tempfile::tempdir()?;
        let data = tmp.path();
        let name = archive::unpack(path, data)?;
        let staging = data.join("book");
        let meta = staging.join(".siyuan");
        let conf = meta.join("conf.json");
        let standalone = !conf.try_exists()?;
        let original = if standalone {
            fs::create_dir_all(&meta)?;
            let bytes = notebook::new_config(&name, 0);
            fs::write(&conf, &bytes)?;
            bytes
        } else {
            workspace::read(&conf, 16 * 1024 * 1024)?
        };
        let config = object(&original)?;
        if !config["name"].as_str().is_some_and(|s| {
            !s.trim().is_empty() && s.len() <= 4096 && !s.contains(char::is_control)
        }) {
            return Err(INVALID);
        }
        if config.get("closed").is_some_and(|v| !v.is_boolean())
            || config.get("sort").is_some_and(|v| !v.is_i64())
        {
            return Err(INVALID);
        }
        let sort = meta.join("sort.json");
        if sort.try_exists()?
            && object(&workspace::read(&sort, 16 * 1024 * 1024)?)?
                .as_object()
                .unwrap()
                .iter()
                .any(|(k, v)| !api::valid(k) || !v.is_i64())
        {
            return Err(INVALID);
        }
        let tx = self
            .0
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let box_doc = meta.join("boxDoc.json");
        let has_hidden = box_doc.try_exists()?;
        let folder = if has_hidden {
            let v = object(&workspace::read(&box_doc, 1024 * 1024)?)?;
            if standalone || v["spec"] != 1 {
                return Err(INVALID);
            }
            let id = v["boxDocID"]
                .as_str()
                .filter(|s| api::valid(s))
                .ok_or(INVALID)?;
            if tx
                .prepare(
                    "SELECT 1 FROM main.books WHERE source_path=?1
                 UNION ALL SELECT 1 FROM source_blocks WHERE block=?1",
                )?
                .exists([id])?
            {
                return Err(COLLISION);
            }
            id.to_owned()
        } else {
            notebook::fresh_folder(&tx)?
        };
        fs::rename(staging, data.join(&folder))?;
        let report = workspace::load_package(&tx, data, &folder)?;
        let book = report.books[0];
        if standalone && report.notes == 0 {
            return Err(INVALID);
        }
        if tx
            .prepare(
                "SELECT 1 FROM main.notes n JOIN source_blocks a ON a.note=n.id
             WHERE n.book=? AND (
                EXISTS(SELECT 1 FROM source_blocks b WHERE b.block=a.block AND b.note<>n.id)
                OR EXISTS(SELECT 1 FROM main.books b WHERE b.source_path=a.block AND b.id<>n.book)
             ) LIMIT 1",
            )?
            .exists([book])?
        {
            return Err(COLLISION);
        }
        {
            let mut q = tx.prepare("SELECT structure,parent FROM main.notes WHERE book=?")?;
            let mut rows = q.query([book])?;
            let mut found = false;
            while let Some(row) = rows.next()? {
                let raw: String = row.get(0)?;
                let root = object(raw.as_bytes())?;
                let mut seen = HashSet::new();
                ids(&root, &mut seen)?;
                if seen.contains(folder.as_str()) {
                    if !has_hidden
                        || root["ID"] != folder
                        || root["Properties"]["custom-hidden"] != "true"
                        || row.get::<_, Option<i64>>(1)?.is_some()
                    {
                        return Err(INVALID);
                    }
                    found = true;
                }
            }
            if found != has_hidden {
                return Err(INVALID);
            }
        }
        // SiYuan marks shared notebooks closed. Open the copy, retaining the
        // archive's exact config in resources.data for the original snapshot.
        if standalone {
            // The document-only package supplied no notebook configuration.
            // Keep generated metadata out of the original snapshot.
            tx.execute(
                "UPDATE resources SET edited=data,data=x'' WHERE workspace=? AND path=?",
                (report.workspace, format!("{folder}/.siyuan/conf.json")),
            )?;
        } else if config["closed"] == true {
            let edited = notebook::replace_field(
                std::str::from_utf8(&original).map_err(|_| INVALID)?,
                "closed",
                "false",
            )?
            .1;
            tx.execute(
                "UPDATE resources SET edited=?,revision=revision+1 WHERE workspace=? AND path=?",
                (
                    edited,
                    report.workspace,
                    format!("{folder}/.siyuan/conf.json"),
                ),
            )?;
        }
        crate::book_state::register(&tx)?;
        tx.commit()?;
        Ok(report)
    }
}
