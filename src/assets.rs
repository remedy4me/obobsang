mod cleanup;
mod organize;
mod rewrite;
pub use organize::{AssetChange, AssetImpact, AssetPreview, DuplicateFile};
pub(crate) use usage::retained;
mod usage;
use crate::{Error, Result, Store, blocks, siyuan};
pub use cleanup::AssetSelection;
pub(crate) use cleanup::init;
use rusqlite::{OptionalExtension, params};
use serde::Serialize;
use serde_json::json;
pub use usage::{AssetReport, AssetUsage, Missing};
pub(crate) use usage::{inspect, unescape};
#[derive(Debug, Serialize)]
pub struct Asset {
    pub id: i64,
    pub path: String,
    pub bytes: i64,
    // Validate explicit ?box= links before opening a PDF. Do not expose the
    // physical workspace path or follow links to unrelated notebooks.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pdf_box: Option<String>,
}

impl Store {
    // 查找范围依次是文档、所在笔记本、工作空间。只返回数据库内的资源。
    pub fn assets(&self, note: i64) -> Result<Vec<Asset>> {
        let mut q = self.0.prepare(
            "WITH scope AS (
      SELECT b.workspace AS ws,b.source_path AS origin,b.source_path||'/' AS book,
        substr(n.source_path,1,length(n.source_path)-3)||'/' AS doc
      FROM notes n JOIN books b ON n.book=b.id WHERE n.id=?
    ), candidates AS (
      SELECT r.id,r.path AS path,length(r.data) AS size,
      CASE WHEN instr(r.path,s.doc||'assets/')=1 THEN length(s.doc)
           WHEN instr(r.path,s.book||'assets/')=1 THEN length(s.book)
           WHEN instr(r.path,'assets/')=1 THEN 0 END AS prefix
      FROM current_resources r JOIN scope s ON s.ws=r.workspace
    )
    SELECT id,path,size,CASE WHEN lower(substr(path,-4))='.pdf' THEN (SELECT origin FROM scope) END FROM (
       SELECT id,substr(path,prefix+1) AS path,size,prefix FROM candidates WHERE prefix IS NOT NULL
       UNION ALL SELECT -id,path,length(data),2147483647 FROM attachments WHERE note=?1 AND EXISTS(SELECT 1 FROM notes WHERE id=?1)
    ) ORDER BY prefix DESC,id",
        )?;
        Ok(q.query_map([note], |r| {
            Ok(Asset {
                id: r.get(0)?,
                path: r.get(1)?,
                bytes: r.get(2)?,
                pdf_box: r.get(3)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?)
    }
    pub fn asset_bytes(&self, id: i64) -> Result<Vec<u8>> {
        self.0.query_row("SELECT data FROM accessible_resources WHERE id=?1 AND instr('/'||path,'/assets/')>0 AND length(data)<=33554432
  UNION ALL SELECT data FROM attachments a WHERE id=-?1 AND EXISTS(SELECT 1 FROM notes WHERE id=a.note) AND length(data)<=33554432",
  [id],|r|r.get(0)).optional()?.ok_or(Error::Invalid("资源不存在或超过 32 MiB 预览上限"))
    }
    pub fn resolve_block(&self, from: i64, target: &str) -> Result<Option<i64>> {
        Ok(self.0.query_row(
    "SELECT n.id FROM source_blocks s JOIN notes n ON s.note=n.id JOIN books b ON n.book=b.id
     JOIN notes origin ON origin.id=?1 JOIN books ob ON ob.id=origin.book
     WHERE s.block=?2 AND n.trash=0 AND (b.workspace IS ob.workspace OR n.book=origin.book)
     ORDER BY n.id=?1 DESC,n.book=origin.book DESC,n.id LIMIT 1",
    params![from,target],|r|r.get(0)).optional()?)
    }
}

impl Store {
    pub fn attach(&self, id: i64, revision: i64, filename: &str, bytes: &[u8]) -> Result<i64> {
        if filename.trim().is_empty()
            || filename.len() > 255
            || filename.contains(['/', '\\', ':'])
            || filename.chars().any(char::is_control)
            || bytes.is_empty()
            || bytes.len() > 32 * 1024 * 1024
        {
            return Err(Error::Invalid(
                "请选用非空、文件名合法且不超过 32 MiB 的附件",
            ));
        }
        let tx = self.0.unchecked_transaction()?;
        let mut root = self.document(id, revision)?;
        let now = blocks::stamp(&tx)?;
        let asset_id = blocks::new_id(&tx, &now)?;
        let suffix = filename
            .rsplit_once('.')
            .map(|p| p.1)
            .filter(|s| {
                !s.is_empty() && s.len() <= 12 && s.bytes().all(|c| c.is_ascii_alphanumeric())
            })
            .unwrap_or("bin")
            .to_ascii_lowercase();
        let path = format!("assets/file-{asset_id}.{suffix}");
        tx.execute(
            "INSERT INTO attachments(note,path,data) VALUES(?,?,?)",
            params![id, path, bytes],
        )?;
        let mut block = blocks::paragraph(&tx, &now, "")?;
        match suffix.as_str() {
            "png" | "jpg" | "jpeg" | "gif" | "webp" => {
                block["Children"] = json!([{"Type":"NodeImage","Data":"span","Children":[
                   {"Type":"NodeBang"},{"Type":"NodeOpenBracket"},{"Type":"NodeLinkText","Data":filename},
                   {"Type":"NodeCloseBracket"},{"Type":"NodeOpenParen"},{"Type":"NodeLinkDest","Data":path},{"Type":"NodeCloseParen"}
                ]}]);
            }
            _ if crate::media::source_mime(&path).is_some() => {
                let video =
                    crate::media::source_mime(&path).is_some_and(|mime| mime.starts_with("video/"));
                let tag = if video { "video" } else { "audio" };
                block["Type"] = json!(if video { "NodeVideo" } else { "NodeAudio" });
                block["Data"] = json!(format!(
                    r#"<{tag} controls="controls" src="{path}"></{tag}>"#
                ));
                block.as_object_mut().unwrap().remove("Children");
            }
            _ => {
                block["Children"] = json!([{"Type":"NodeTextMark","TextMarkType":"a",
             "TextMarkAHref":path,"TextMarkTextContent":crate::siyuan::encode_mark(filename)}])
            }
        }
        blocks::touch(&mut root, &now)?;
        root["Children"]
            .as_array_mut()
            .ok_or(Error::Invalid("文档缺少块列表"))?
            .push(block);
        let raw = serde_json::to_string(&root).map_err(|_| Error::Invalid("无法序列化文档"))?;
        let (_, draft) = siyuan::parse(&raw)?;
        let next = self.write_revision(id, revision, draft, Some(raw))?;
        tx.commit()?;
        Ok(next)
    }
    pub fn attachment(&self, id: i64) -> Result<(String, Vec<u8>)> {
        let (path, data): (String, Vec<u8>) = self.0.query_row(
            "SELECT path,data FROM accessible_resources WHERE id=?1 AND instr('/'||path,'/assets/')>0
             UNION ALL SELECT path,data FROM attachments a WHERE id=-?1 AND EXISTS(SELECT 1 FROM notes WHERE id=a.note)",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let file = path
            .rsplit('/')
            .next()
            .ok_or(Error::Invalid("无效附件路径"))?;
        if matches!(file, "" | "." | "..") || file.contains(['\\', ':', '\0']) {
            return Err(Error::Invalid("无效附件名"));
        }
        Ok((file.to_owned(), data))
    }
}
