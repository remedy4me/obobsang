//! A desktop request supplies one local document or a SiYuan block link.
//! The webview never chooses a path. Import requires a matching preview of
//! the current file and consumes the request on success.
use crate::{Draft, Error, Result, Store, check, md_import::TextFile, siyuan, workspace};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
};

mod inbox;
pub use inbox::Inbox;

const INVALID: Error = Error::Invalid("请选择一个本地文件的绝对路径或思源块链接");
const STALE: Error = Error::Invalid("文件已变化或已导入，请重新打开文件");
const PREVIEW_BYTES: usize = 4096;

enum Request {
    Empty,
    Link(String),
    Document(PathBuf),
}

pub struct Launch(Request);

#[derive(Debug, Serialize)]
pub struct Existing {
    pub id: i64,
    pub title: String,
    pub trash: bool,
    pub same: bool,
}

#[derive(Debug, Serialize)]
pub struct Review {
    pub path: PathBuf,
    pub name: String,
    pub kind: &'static str,
    pub title: String,
    pub bytes: usize,
    pub preview: String,
    pub truncated: bool,
    pub token: String,
    pub existing: Option<Existing>,
}

impl Launch {
    pub fn from_args(args: impl IntoIterator<Item = OsString>) -> Result<Self> {
        let mut args = args.into_iter();
        let first = match args.next() {
            Some(flag) if flag == "--open" => args.next(),
            arg => arg,
        };
        // Desktop menus omit the %u argument when there is no selection.
        let Some(arg) = first else {
            return Ok(Self(Request::Empty));
        };
        let arg = arg.into_string().map_err(|_| INVALID)?;
        if args.next().is_some() || arg.chars().any(char::is_control) {
            return Err(INVALID);
        }
        if arg.starts_with("siyuan://blocks/") {
            return Ok(Self(Request::Link(arg)));
        }
        let path = if arg.starts_with("file://") {
            let uri = url::Url::parse(&arg).map_err(|_| INVALID)?;
            if uri.host().is_some()
                || uri.query().is_some()
                || uri.fragment().is_some()
                || arg.contains('\\')
                || arg.trim() != arg
                || arg.split('%').skip(1).any(|tail| {
                    !tail
                        .get(..2)
                        .is_some_and(|hex| hex.bytes().all(|b| b.is_ascii_hexdigit()))
                })
            {
                return Err(INVALID);
            }
            uri.to_file_path().map_err(|_| INVALID)?
        } else {
            PathBuf::from(arg)
        };
        let raw = path.to_str().ok_or(INVALID)?;
        if !path.is_absolute()
            || raw.starts_with("//")
            || raw.starts_with(r"\\")
            || raw.chars().any(char::is_control)
        {
            return Err(INVALID);
        }
        Ok(Self(Request::Document(path)))
    }

    pub fn link(&self) -> Option<&str> {
        match &self.0 {
            Request::Link(link) => Some(link),
            _ => None,
        }
    }

    pub fn preview(&self, store: &Store) -> Result<Option<Review>> {
        let Request::Document(path) = &self.0 else {
            return Ok(None);
        };
        let (name, kind, raw, token) = read(path)?;
        let bytes = raw.len();
        let (mut draft, existing) = if kind == "sy" {
            let (source_id, draft) = siyuan::parse(&raw)?;
            let existing = siyuan::existing_document(&store.0, &source_id)?.map(|id| {
                store.0.query_row(
                    "SELECT title,trash,structure IS ?2 AND title=?3 AND body=?4 FROM notes WHERE id=?1",
                    (id,&raw,&draft.title,&draft.body),
                    |row| Ok(Existing {
                        id, title: row.get(0)?, trash: row.get(1)?, same: row.get(2)?,
                    }),
                )
            }).transpose()?;
            (draft, existing)
        } else {
            let title = name.rsplit_once('.').ok_or(INVALID)?.0;
            if title.trim().is_empty() || name.contains('\\') {
                return Err(INVALID);
            }
            (
                Draft {
                    title: title.to_owned(),
                    body: raw,
                },
                None,
            )
        };
        check(&draft)?;
        let truncated = draft.body.len() > PREVIEW_BYTES;
        draft
            .body
            .truncate(draft.body.floor_char_boundary(PREVIEW_BYTES));
        Ok(Some(Review {
            path: path.clone(),
            name,
            kind,
            title: draft.title,
            bytes,
            preview: draft.body,
            truncated,
            token,
            existing,
        }))
    }

    pub fn import(&mut self, store: &mut Store, book: i64, token: &str) -> Result<i64> {
        let Request::Document(path) = &self.0 else {
            return Err(STALE);
        };
        let (name, kind, content, current) = read(path)?;
        if token != current {
            return Err(STALE);
        }
        let ids = if kind == "sy" {
            store.import(book, vec![content])?
        } else {
            store.import_text(book, vec![TextFile { name, content }])?
        };
        self.0 = Request::Empty;
        ids.into_iter().next().ok_or(STALE)
    }
}

fn read(path: &Path) -> Result<(String, &'static str, String, String)> {
    let name = path.file_name().and_then(|s| s.to_str()).ok_or(INVALID)?;
    let extension = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let (kind, limit) = match extension.as_str() {
        "sy" => ("sy", siyuan::MAX_DOCUMENT_BYTES),
        "md" | "markdown" => ("markdown", 8 * 1024 * 1024),
        "txt" => ("text", 8 * 1024 * 1024),
        _ => return Err(Error::Invalid("仅支持 .sy、.md、.markdown 和 .txt 文件")),
    };
    let bytes = workspace::read(path, limit as u64)?;
    let mut hash = Sha256::new();
    hash.update(path.as_os_str().as_encoded_bytes());
    hash.update([0]);
    hash.update(&bytes);
    let token = base64::Engine::encode(
        &base64::engine::general_purpose::URL_SAFE_NO_PAD,
        hash.finalize(),
    );
    let content = String::from_utf8(bytes).map_err(|_| Error::Invalid("文件不是 UTF-8"))?;
    Ok((name.to_owned(), kind, content, token))
}
