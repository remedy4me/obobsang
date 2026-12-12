//! The native renderer gets opaque, local image paths. Never accept a URL,
//! filesystem path, workspace selector or browser-supplied MIME as authority.
use crate::{Error, Result, Store, api, block_dom, blocks};
use image::{
    AnimationDecoder, DynamicImage, ImageDecoder, ImageFormat, Limits,
    codecs::{gif::GifDecoder, jpeg::JpegDecoder, png::PngDecoder, webp::WebPDecoder},
};
use rusqlite::{Connection, Transaction, TransactionBehavior, params};
use serde_json::{Value, json};
use std::io::Cursor;

const MAX_FILE: usize = 16 << 20;
const MAX_BATCH: usize = 32 << 20;
const UNAVAILABLE: Error = Error::Invalid("资源不可用或路径不明确");
const BAD: Error = Error::Invalid("仅支持有效的静态 PNG、JPEG、GIF 和 WebP 图片");
const OWNER: Error = Error::Invalid("上传目标不明确，请重新打开文档");

fn format(path: &str) -> Result<ImageFormat> {
    if !block_dom::local_image(path) {
        return Err(BAD);
    }
    match ImageFormat::from_path(path) {
        Ok(fmt @ (ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::Gif | ImageFormat::WebP)) => {
            Ok(fmt)
        }
        _ => Err(BAD),
    }
}

fn bounded<D: ImageDecoder>(mut decoder: D, limits: Limits) -> Result<D> {
    let (w, h) = decoder.dimensions();
    if w == 0 || h == 0 || u64::from(w) * u64::from(h) > 12_000_000 {
        return Err(BAD);
    }
    decoder.set_limits(limits).map_err(|_| BAD)?;
    Ok(decoder)
}

fn verify(path: &str, bytes: &[u8]) -> Result<ImageFormat> {
    let fmt = format(path)?;
    if bytes.is_empty() || bytes.len() > MAX_FILE || image::guess_format(bytes).ok() != Some(fmt) {
        return Err(BAD);
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(96 << 20);
    let input = Cursor::new(bytes);
    match fmt {
        ImageFormat::Png if bytes.ends_with(b"\0\0\0\0IEND\xaeB\x60\x82") => {
            // Check chunk boundaries, reject APNG and trailing data, and
            // avoid expanding optional compressed metadata during validation.
            let pixels = crate::ocr_engine::png(bytes).map_err(|_| BAD)?;
            let d =
                PngDecoder::with_limits(Cursor::new(pixels), limits.clone()).map_err(|_| BAD)?;
            DynamicImage::from_decoder(bounded(d, limits)?).map_err(|_| BAD)?;
        }
        ImageFormat::Jpeg => {
            // Also check the end marker, JPEG decoders can repair truncation.
            crate::ocr_engine::jpeg(bytes).map_err(|_| BAD)?;
            let d = JpegDecoder::new(input).map_err(|_| BAD)?;
            DynamicImage::from_decoder(bounded(d, limits)?).map_err(|_| BAD)?;
        }
        ImageFormat::Gif if bytes.last() == Some(&0x3b) => {
            let d = GifDecoder::new(input).map_err(|_| BAD)?;
            let mut frames = bounded(d, limits)?.into_frames();
            frames.next().ok_or(BAD)?.map_err(|_| BAD)?;
            if frames.next().is_some() {
                return Err(BAD);
            }
        }
        ImageFormat::WebP
            if bytes.len() >= 12
                && u32::from_le_bytes(bytes[4..8].try_into().map_err(|_| BAD)?) as usize
                    == bytes.len() - 8 =>
        {
            let d = WebPDecoder::new(input).map_err(|_| BAD)?;
            if d.has_animation() {
                return Err(BAD);
            }
            DynamicImage::from_decoder(bounded(d, limits)?).map_err(|_| BAD)?;
        }
        _ => return Err(BAD),
    }
    Ok(fmt)
}

// Paths in Protyle have no notebook identity. Detect collisions before
// visibility filtering so that closing a notebook cannot redirect its URLs.
fn lookup(db: &Connection, path: &str, owner: Option<i64>) -> Result<i64> {
    format(path)?;
    let mut lookup = db.prepare_cached(
        "SELECT -id FROM main.attachments WHERE path=?1
         UNION ALL SELECT id FROM main.resources WHERE path=?1 OR
         (instr(path,'/assets/')>0 AND substr(path,instr(path,'/assets/')+1)=?1) LIMIT 2",
    )?;
    let mut hits = lookup.query([path])?;
    let key: i64 = hits.next()?.ok_or(UNAVAILABLE)?.get(0)?;
    if hits.next()?.is_some() {
        return Err(UNAVAILABLE);
    }
    let allowed = if key < 0 {
        db.prepare_cached(
            "SELECT 1 FROM attachments a JOIN notes n ON n.id=a.note
             WHERE a.id=-?1 AND (?2 IS NULL OR n.id=?2) AND n.trash=0
             AND a.path=?3 AND length(a.data) BETWEEN 1 AND ?4",
        )?
        .exists(params![key, owner, path, MAX_FILE])?
    } else {
        // Mirror the book/document/global precedence of Store::assets,
        // but never serve a folder merely because its suffix looks right.
        db.prepare_cached(
            "SELECT 1 FROM current_resources r JOIN books b ON b.workspace=r.workspace
             WHERE r.id=?1 AND length(r.data) BETWEEN 1 AND ?4 AND (
                ((r.path=?3 OR r.path=b.source_path||'/'||?3)
                  AND (?2 IS NULL OR EXISTS(SELECT 1 FROM notes n WHERE n.id=?2 AND n.book=b.id AND n.trash=0)))
                OR EXISTS(SELECT 1 FROM notes n WHERE n.book=b.id AND n.trash=0
                   AND (?2 IS NULL OR n.id=?2) AND substr(n.source_path,-3)='.sy'
                   AND r.path=substr(n.source_path,1,length(n.source_path)-3)||'/'||?3)
             ) LIMIT 1")?.exists(params![key,owner,path,MAX_FILE])?
    };
    if !allowed {
        return Err(UNAVAILABLE);
    }
    Ok(key)
}

// Used inside the same renderer transaction that writes the native image.
pub(crate) fn check_images(db: &Connection, row: i64, node: &Value) -> Result<()> {
    let mut stack = vec![node];
    while let Some(n) = stack.pop() {
        if n["Type"] == "NodeImage" {
            let path = n["Children"][5]["Data"].as_str().ok_or(BAD)?;
            lookup(db, path, Some(row))?;
        } else if let Some(children) = n["Children"].as_array() {
            stack.extend(children)
        }
    }
    Ok(())
}

fn stem(name: &str) -> Result<(&str, String)> {
    if name.len() > 220
        || name.contains('/')
        || name.trim() != name
        || !block_dom::local_image(&format!("assets/{name}"))
    {
        return Err(BAD);
    }
    let (base, ext) = name.rsplit_once('.').ok_or(BAD)?;
    let plain = if api::valid(base) {
        "asset"
    } else if let Some((prefix, id)) = base
        .len()
        .checked_sub(22)
        .and_then(|n| base.split_at_checked(n))
        && api::valid(id)
    {
        let prefix = prefix.trim_end_matches('-');
        if prefix.is_empty() || api::valid(prefix) {
            "asset"
        } else {
            prefix
        }
    } else {
        base
    };
    Ok((plain, ext.to_ascii_lowercase()))
}

fn save(tx: &Transaction<'_>, row: i64, name: &str, bytes: &[u8], now: &str) -> Result<String> {
    let (base, ext) = stem(name)?;
    // Reuse same-name bytes only within this active document. No hash or
    // filename lookup in another workspace is exposed to the renderer.
    let mut candidates = tx.prepare_cached(
        "SELECT path FROM attachments WHERE note=?1 AND length(data)=?2 AND data=?3",
    )?;
    for candidate in
        candidates.query_map(params![row, bytes.len(), bytes], |r| r.get::<_, String>(0))?
    {
        let path = candidate?;
        if let Some(file) = path.strip_prefix("assets/")
            && stem(file).is_ok_and(|(s, e)| s.eq_ignore_ascii_case(base) && e == ext)
            && lookup(tx, &path, Some(row)).is_ok()
        {
            return Ok(path);
        }
    }
    let path = format!("assets/{base}-{}.{ext}", blocks::new_id(tx, now)?);
    tx.execute(
        "INSERT INTO attachments(note,path,data) VALUES(?,?,?)",
        params![row, path, bytes],
    )?;
    lookup(tx, &path, Some(row))?;
    Ok(path)
}

impl Store {
    /// Takes a decoded, relative assets/ path, with no query or fragment.
    pub fn renderer_asset(&self, path: &str) -> Result<(String, Vec<u8>)> {
        let tx = self.0.unchecked_transaction()?;
        let key = lookup(&tx, path, None)?;
        let bytes = self.asset_bytes(key)?;
        tx.commit()?;
        let fmt = verify(path, &bytes)?;
        Ok((fmt.to_mime_type().into(), bytes))
    }

    /// Native /api/asset/upload response. The subsequent Protyle transaction,
    /// never the upload itself, inserts the image at the editor selection.
    pub fn renderer_upload(&self, id: &str, files: Vec<(String, Vec<u8>)>) -> Result<Value> {
        if !api::valid(id) {
            return Err(OWNER);
        }
        if files.len() > 32 || files.iter().map(|(_, bytes)| bytes.len()).sum::<usize>() > MAX_BATCH
        {
            return Err(Error::Invalid("每批最多 32 张图片，合计不超过 32 MiB"));
        }
        // Validate potentially expensive input before taking the write lock.
        let mut checked = Vec::with_capacity(files.len());
        for (name, bytes) in files {
            stem(&name)?;
            let valid = verify(&format!("assets/{name}"), &bytes).is_ok();
            checked.push((name, bytes, valid));
        }
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        let row = {
            let mut stmt = tx.prepare_cached(
                "SELECT n.id FROM source_blocks s JOIN notes n ON n.id=s.note
                WHERE s.block=?1 AND n.trash=0 AND n.structure IS NOT NULL LIMIT 2",
            )?;
            let mut hits = stmt.query([id])?;
            let row: i64 = hits.next()?.ok_or(OWNER)?.get(0)?;
            if hits.next()?.is_some() {
                return Err(OWNER);
            }
            row
        };
        let now = blocks::stamp(&tx)?;
        let mut map = serde_json::Map::new();
        let mut success = vec![];
        let mut errors = vec![];
        let mut failed = vec![];
        for (index, (name, bytes, valid)) in checked.into_iter().enumerate() {
            if valid {
                let path = save(&tx, row, &name, &bytes, &now)?;
                success.push(json!({"index":index,"name":name,"path":path}));
                map.insert(name, Value::String(path));
            } else {
                failed.push(json!({"index":index,"name":name,"error":BAD.to_string()}));
                errors.push(name);
            }
        }
        tx.commit()?;
        Ok(
            json!({"code":0,"msg":"","data":{"errFiles":if errors.is_empty(){Value::Null}else{json!(errors)},
            "failedFiles":failed,"succFiles":success,"succMap":map}}),
        )
    }
}
