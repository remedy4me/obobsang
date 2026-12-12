use super::{array, board_layout, gallery_layout, text};
use crate::{Error, Result, Store};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use rusqlite::{OptionalExtension, params};
use serde::Serialize;
use serde_json::Value;
use std::{cell::RefCell, collections::HashMap};

#[derive(Default)]
pub(crate) struct CoverCache {
    last: RefCell<Option<Index>>,
}
struct Index {
    id: i64,
    revision: i64,
    view: String,
    paths: HashMap<String, String>,
}

#[derive(Serialize, Debug)]
pub struct CoverSettings {
    pub ratio: f64,
    pub fit: bool,
}

pub(super) fn settings(view: &Value) -> Option<CoverSettings> {
    let g = &view[text(&view["type"])];
    if !(gallery_layout(view) || board_layout(view))
        || g["coverFrom"] != 2
        || text(&g["coverFromAssetKeyID"]).is_empty()
    {
        return None;
    }
    Some(CoverSettings {
        ratio: ratio(g),
        fit: g["fitImage"] == true,
    })
}
pub(crate) fn ratio(g: &Value) -> f64 {
    g["cardAspectRatioValue"]
        .as_f64()
        .filter(|r| (0.25..=2.5).contains(r))
        .unwrap_or_else(|| match g["cardAspectRatio"].as_u64() {
            Some(1) => 9. / 16.,
            Some(2) => 4. / 3.,
            Some(3) => 3. / 4.,
            Some(4) => 3. / 2.,
            Some(5) => 2. / 3.,
            Some(6) => 1.,
            _ => 16. / 9.,
        })
}

pub(crate) fn local_image(cell: &Value) -> Option<&str> {
    if cell["type"] != "mAsset" {
        return None;
    }
    // Follow SiYuan's first image, even when that image isn't safe to load.
    let asset = array(&cell["mAsset"])
        .iter()
        .find(|asset| asset["type"] == "image")?;
    let path = text(&asset["content"]);
    if !path.starts_with("assets/")
        || path.len() > 4096
        || path.contains(['\\', ':', '?', '#', '%'])
        || path.chars().any(char::is_control)
        || path
            .split('/')
            .any(|s| s.is_empty() || s == "." || s == ".." || s.trim() != s)
    {
        return None;
    }
    let ext = path.rsplit_once('.')?.1;
    ["png", "jpg", "jpeg"]
        .iter()
        .any(|s| ext.eq_ignore_ascii_case(s))
        .then_some(path)
}

fn index(id: i64, revision: i64, doc: &Value, view: &Value) -> Result<Index> {
    let name = text(&view["id"]);
    if name.is_empty()
        || name.len() > 256
        || array(&doc["views"])
            .iter()
            .filter(|v| v["id"] == name)
            .count()
            != 1
    {
        return Err(super::invalid());
    }
    let mut index = Index {
        id,
        revision,
        view: name.into(),
        paths: HashMap::new(),
    };
    let fields = array(&doc["keyValues"]);
    let column = &view[text(&view["type"])]["coverFromAssetKeyID"];
    let Some(images) = fields
        .iter()
        .find(|f| f["key"]["id"] == *column && f["key"]["type"] == "mAsset")
        .filter(|_| settings(view).is_some())
    else {
        return Ok(index);
    };
    let mut primary = fields.iter().filter(|f| f["key"]["type"] == "block");
    let rows = primary.next().ok_or_else(super::invalid)?;
    if primary.next().is_some() {
        return Err(super::invalid());
    }
    let ids: std::collections::HashSet<_> = array(&rows["values"])
        .iter()
        .map(|v| text(&v["blockID"]))
        .collect();
    // Only one bounded index per connection. Never cache image bytes.
    let mut budget = 8 * 1024 * 1024;
    for cell in array(&images["values"]) {
        let row = text(&cell["blockID"]);
        if !ids.contains(row) {
            continue;
        }
        if let Some(path) = local_image(cell) {
            let size = path.len() + row.len();
            if size > budget || index.paths.len() >= 65536 {
                return Err(Error::Invalid("画廊封面索引过大"));
            }
            budget -= size;
            index.paths.insert(row.into(), path.into());
        }
    }
    Ok(index)
}

pub(super) fn mark(
    db: &Store,
    id: i64,
    revision: i64,
    doc: &Value,
    view: &Value,
    rows: &mut [super::Row],
) {
    let entry = index(id, revision, doc, view).ok();
    for row in rows {
        row.has_cover = entry
            .as_ref()
            .is_some_and(|e| e.paths.contains_key(&row.id));
    }
    db.1.last.replace(entry);
}

impl Store {
    /// Resolve a gallery row against its current AV revision. The caller
    /// supplies no asset paths. Missing, unsafe or ambiguous images return None.
    pub fn gallery_cover(
        &self,
        id: i64,
        revision: i64,
        view: &str,
        row: &str,
    ) -> Result<Option<String>> {
        let read = self.0.unchecked_transaction()?;
        let (workspace, current, path): (i64, i64, String) = read.query_row(
            "SELECT workspace,revision,path FROM accessible_resources WHERE id=?",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        if current != revision {
            return Err(Error::Conflict);
        }
        // Only top-level AVs and notebook-scoped guides. Disallow paths such
        // as assets/storage/av/... even if the blob looks like a valid AV.
        let (scope, file) = if let Some(file) = path.strip_prefix("storage/av/") {
            ("", file)
        } else {
            let (book, file) = path.split_once("/storage/av/").ok_or_else(super::invalid)?;
            if book.is_empty()
                || book.contains('/')
                || !read.query_row(
                    "SELECT EXISTS(SELECT 1 FROM books WHERE workspace=? AND source_path=?)",
                    params![workspace, book],
                    |r| r.get::<_, bool>(0),
                )?
            {
                return Err(super::invalid());
            }
            (book, file)
        };
        if file.contains('/') || !file.ends_with(".json") || view.is_empty() {
            return Err(super::invalid());
        }
        let mut cache = self.1.last.borrow_mut();
        if !cache
            .as_ref()
            .is_some_and(|e| e.id == id && e.revision == revision && e.view == view)
        {
            let (_, _, doc) = self.av(id)?;
            let selected = array(&doc["views"])
                .iter()
                .find(|v| v["id"] == view && (gallery_layout(v) || board_layout(v)))
                .ok_or_else(super::invalid)?;
            *cache = Some(index(id, revision, &doc, selected)?);
        }
        let Some(asset) = cache.as_ref().and_then(|e| e.paths.get(row)) else {
            return Ok(None);
        };
        // Export can move an AV from a notebook to storage/av. A workspace
        // AV may use a unique notebook copy, but never guess between copies.
        // Count every candidate before applying size limits, including shadows.
        let bytes: Option<Vec<u8>> = read
            .query_row(
                "WITH candidates AS (
              SELECT id FROM current_resources WHERE workspace=?1 AND path IN (
                SELECT ?2 UNION ALL
                SELECT source_path||'/'||?2 FROM books
                WHERE workspace=?1 AND (?3='' OR source_path=?3)
              ) LIMIT 2
            )
            SELECT data FROM accessible_resources WHERE id=(SELECT min(id) FROM candidates HAVING count(*)=1)
              AND length(data) BETWEEN 1 AND 2000000",
                params![workspace, asset, scope],
                |r| r.get(0),
            )
            .optional()?;
        drop(read);
        let Some(bytes) = bytes else { return Ok(None) };
        let Ok(image) = crate::ocr_engine::image(&bytes) else {
            return Ok(None);
        };
        let png = asset
            .rsplit_once('.')
            .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("png"));
        if png != image.starts_with(b"\x89PNG") {
            return Ok(None);
        }
        let mut url = if png {
            "data:image/png;base64,"
        } else {
            "data:image/jpeg;base64,"
        }
        .to_owned();
        STANDARD.encode_string(image, &mut url);
        Ok(Some(url))
    }
}
