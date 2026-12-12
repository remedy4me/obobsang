use crate::{Error, Result, Store};
use rusqlite::{OptionalExtension, params};
use serde::Serialize;
#[derive(Debug, Serialize)]
pub struct Asset {
    pub id: i64,
    pub path: String,
    pub bytes: i64,
}

impl Store {
    // 查找范围依次是文档、所在笔记本、工作空间。只返回数据库内的资源。
    pub fn assets(&self, note: i64) -> Result<Vec<Asset>> {
        let mut q=self.0.prepare(
   "WITH scope AS (
      SELECT b.workspace AS ws,b.source_path||'/' AS book,
        substr(n.source_path,1,length(n.source_path)-3)||'/' AS doc
      FROM notes n JOIN books b ON n.book=b.id WHERE n.id=?
    ), candidates AS (
      SELECT r.id,r.path AS path,length(r.data) AS size,
      CASE WHEN instr(r.path,s.doc||'assets/')=1 THEN length(s.doc)
           WHEN instr(r.path,s.book||'assets/')=1 THEN length(s.book)
           WHEN instr(r.path,'assets/')=1 THEN 0 END AS prefix
      FROM resources r JOIN scope s ON s.ws=r.workspace
    )
    SELECT id,substr(path,prefix+1),size FROM candidates WHERE prefix IS NOT NULL ORDER BY prefix DESC,id")?;
        Ok(q.query_map([note], |r| {
            Ok(Asset {
                id: r.get(0)?,
                path: r.get(1)?,
                bytes: r.get(2)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?)
    }
    pub fn asset_bytes(&self, id: i64) -> Result<Vec<u8>> {
        self.0.query_row("SELECT data FROM resources WHERE id=? AND instr('/'||path,'/assets/')>0 AND length(data)<=33554432",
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
