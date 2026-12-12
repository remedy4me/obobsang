//! Resolve a media player by its location in a saved document revision.
//! Neither IPC endpoint accepts a filename, URL, or arbitrary resource ID.
mod source;
use crate::{Error, Result, Store, blocks, siyuan};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::Serialize;
use serde_json::{Value, json};
use sha2_10::{Digest, Sha256};
use source::Source;
#[cfg(target_os = "linux")]
pub(crate) use source::element as element_source;
pub(crate) use source::mime as source_mime;

const MISSING: Error = Error::Invalid("找不到当前文档可用的媒体文件，可能未导入或已移入回收站");
const STALE: Error = Error::Invalid("文档或媒体已变化，请重新打开播放器");
const INVALID: Error = Error::Invalid("媒体文件内容与格式不符或已损坏");

#[derive(Debug, Serialize)]
pub struct Media {
    pub token: String,
    pub name: String,
    pub mime: &'static str,
    pub start_ms: Option<u64>,
    pub end_ms: Option<u64>,
    pub bytes: usize,
    pub asset: i64,
}
struct Bound {
    doc: Value,
    source: Source,
    info: Media,
}

pub(crate) fn locate(
    db: &Connection,
    id: i64,
    key: &str,
    qualified: Option<&str>,
) -> Result<Option<(i64, usize, i64, bool)>> {
    // A present but quarantined document-specific resource must not silently
    // resolve to a different file at a less specific scope.
    db.prepare_cached(
        "WITH origin AS (
             SELECT b.workspace ws,b.source_path folder,substr(n.source_path,1,length(n.source_path)-3) doc
             FROM notes n JOIN books b ON b.id=n.book WHERE n.id=?1 AND n.trash=0
         ), files AS (
             SELECT -a.id asset,length(a.data) bytes,0 generation,0 hidden,0 priority
             FROM attachments a WHERE a.note=?1 AND a.path=?2 AND ?3 IS NULL
             UNION ALL SELECT r.id,length(r.data),coalesce(q.version,0),coalesce(q.hidden,0),
             CASE WHEN r.path=s.doc||'/'||?2 THEN 1 WHEN r.path=s.folder||'/'||?2 THEN 2 ELSE 3 END
             FROM origin s JOIN resources r ON s.ws=r.workspace
             LEFT JOIN asset_quarantine q ON q.asset=r.id
             WHERE r.path IN (?2,s.doc||'/'||?2,s.folder||'/'||?2)
               AND (?3 IS NULL OR (s.folder=?3 AND r.path=?3||'/'||?2))
         ) SELECT asset,bytes,generation,hidden FROM files ORDER BY priority LIMIT 1",
    )?.query_row(params![id,key,qualified],|row|{
        Ok((row.get(0)?,row.get(1)?,row.get(2)?,row.get(3)?))
    }).optional().map_err(Into::into)
}

fn recognizable(data: &[u8], mime: &str) -> bool {
    let tag = |start: usize, magic: &[u8]| data.get(start..start + magic.len()) == Some(magic);
    if data.len() < 16 {
        return false;
    }
    match mime {
        "audio/wav" => tag(0, b"RIFF") && tag(8, b"WAVE"),
        "audio/flac" => tag(0, b"fLaC"),
        "audio/ogg" => tag(0, b"OggS") && data[4] == 0,
        "audio/aac" => data[0] == 0xff && data[1] & 0xf6 == 0xf0,
        "audio/mpeg" => {
            let offset = if tag(0, b"ID3") {
                if data[6..10].iter().any(|b| *b > 127) {
                    return false;
                }
                10 + data[6..10]
                    .iter()
                    .fold(0usize, |n, b| (n << 7) + *b as usize)
            } else {
                0
            };
            data.get(offset..offset + 3).is_some_and(|b| {
                b[0] == 0xff && b[1] & 0xe0 == 0xe0 && b[1] & 6 != 0 && b[2] & 12 != 12
            })
        }
        "audio/webm" | "video/webm" | "video/x-matroska" => tag(0, &[0x1a, 0x45, 0xdf, 0xa3]),
        "audio/mp4" | "video/mp4" | "video/quicktime" => {
            // Reject reference movies, fragmented streams and non-local data references.
            tag(4, b"ftyp")
                && !data.windows(4).enumerate().any(|(i, w)| {
                    matches!(w, b"moof" | b"rmra" | b"rdrf" | b"urn ")
                        || (w == b"url " && !tag(i + 4, &[0, 0, 0, 1]))
                })
        }
        _ => false,
    }
}

impl Store {
    fn bind_media(&self, id: i64, revision: i64, path: &[usize]) -> Result<Bound> {
        let version:i64=self.0.query_row(
            "SELECT coalesce(f.version,0) FROM notes n JOIN books b ON b.id=n.book
             LEFT JOIN book_flags f ON f.book=b.id WHERE n.id=? AND n.revision=? AND n.trash=0 AND n.structure IS NOT NULL",
            params![id,revision],|r|r.get(0)).optional()?.ok_or(STALE)?;
        let doc = self.read_document(id, revision, false)?;
        let source = Source::parse(&doc, path)?;
        let scope = source.folder.as_deref();
        if source.literal != source.key && locate(&self.0, id, &source.literal, scope)?.is_some() {
            return Err(Error::Invalid("媒体路径有歧义，请核对编码与文件名"));
        }
        let Some((asset, bytes, generation, false)) = locate(&self.0, id, &source.key, scope)?
        else {
            return Err(MISSING);
        };
        if bytes == 0 {
            return Err(INVALID);
        }
        if bytes > 32 << 20 {
            return Err(Error::Invalid("媒体超过 32 MiB 预览上限"));
        }
        let mut hash = Sha256::new();
        hash.update(format!("media1/{id}/{revision}/{path:?}/{version}/{asset}/{bytes}/{generation}/{:?}/{:?}/{:?}/{:?}",source.key,scope,source.start,source.end));
        let info = Media {
            token: format!("{:x}", hash.finalize()),
            name: source.key.rsplit('/').next().unwrap_or_default().to_owned(),
            mime: source.mime,
            start_ms: source.start,
            end_ms: source.end,
            bytes,
            asset,
        };
        Ok(Bound { doc, source, info })
    }
    pub fn media_info(&self, id: i64, revision: i64, path: &[usize]) -> Result<Media> {
        let _tx = self.0.unchecked_transaction()?;
        Ok(self.bind_media(id, revision, path)?.info)
    }
    pub fn media_bytes(
        &self,
        id: i64,
        revision: i64,
        path: &[usize],
        token: &str,
    ) -> Result<Vec<u8>> {
        let _tx = self.0.unchecked_transaction()?;
        let info = self.bind_media(id, revision, path)?.info;
        if info.token != token {
            return Err(STALE);
        }
        self.checked_audio_video(&info)
    }
    fn checked_audio_video(&self, info: &Media) -> Result<Vec<u8>> {
        let data = self.asset_bytes(info.asset)?;
        if !recognizable(&data, info.mime) {
            return Err(INVALID);
        }
        Ok(data)
    }
    pub fn media_mark(
        &self,
        id: i64,
        revision: i64,
        path: &[usize],
        token: &str,
        ms: u64,
        caption: &str,
    ) -> Result<i64> {
        let caption = caption.trim();
        if caption.len() > 512 || caption.chars().any(char::is_control) {
            return Err(Error::Invalid(
                "时间标记说明最多 512 字节，不能包含控制字符",
            ));
        }
        let db = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        let Bound {
            mut doc,
            source,
            info,
        } = self.bind_media(id, revision, path)?;
        if info.token != token {
            return Err(STALE);
        }
        let url = source.link(ms)?;
        self.checked_audio_video(&info)?;
        let mut label = format!(
            "▶ {:02}:{:02}:{:02}.{:03}",
            ms / 3_600_000,
            ms / 60_000 % 60,
            ms / 1000 % 60,
            ms % 1000
        );
        if !caption.is_empty() {
            label.push(' ');
            label.push_str(caption)
        }
        let now = blocks::stamp(&db)?;
        let key = crate::notebook::fresh_folder(&db)?;
        let paragraph = json!({
            "Type":"NodeParagraph","ID":key,"Properties":{"id":key,"updated":now},
            "Children":[{"Type":"NodeTextMark","TextMarkType":"a","TextMarkAHref":url,
                "TextMarkTextContent":siyuan::encode_mark(&label)}]
        });
        // The encoded link must still identify this exact file on re-open.
        let check = Source::parse(&paragraph, &[0])?;
        if check.key != source.key
            || check.folder != source.folder
            || (check.literal != check.key
                && locate(&db, id, &check.literal, check.folder.as_deref())?.is_some())
        {
            return Err(Error::Invalid(
                "编码后时间链接与其他资源重名，请先处理文件名",
            ));
        }
        doc["Children"].as_array_mut().ok_or(STALE)?.push(paragraph);
        blocks::touch(&mut doc, &now)?;
        let raw = doc.to_string();
        let (_, draft) = siyuan::parse(&raw)?;
        let next = self.write_revision(id, revision, draft, Some(raw))?;
        db.commit()?;
        Ok(next)
    }
}
