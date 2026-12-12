//! Inspect an immutable ZIP image. Never use member paths on the filesystem.
use super::{LOCALE_LIMIT, LOCALES, MANIFEST_LIMIT, SCRIPT_LIMIT, package::Code};
use crate::{Error, Result};
use sha2_10::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::{self, Cursor, Read},
};
use zip::{CompressionMethod, ZipArchive};

const BAD: Error = Error::Invalid("ZIP 损坏，或包含不支持的压缩方式、链接或路径");
const TOO_LARGE: Error = Error::Invalid("压缩包内容过大或条目过多");
const MANIFEST: Error =
    Error::Invalid("请在 ZIP 根目录或唯一的外层目录放置对应的清单和入口文件，不要混入其他集市清单");
const MIB: u64 = 1024 * 1024;
const MAX: u64 = 64 * MIB;
const MANIFESTS: [&str; 5] = [
    "plugin.json",
    "theme.json",
    "widget.json",
    "icon.json",
    "template.json",
];

fn u16le(data: &[u8], pos: usize) -> usize {
    u16::from_le_bytes(data[pos..pos + 2].try_into().unwrap()) as usize
}
fn u32le(data: &[u8], pos: usize) -> u64 {
    u32::from_le_bytes(data[pos..pos + 4].try_into().unwrap()).into()
}
type Zip<'a> = ZipArchive<Cursor<&'a [u8]>>;

fn open(data: &[u8]) -> Result<Zip<'_>> {
    // Bound allocation before building the index, including archives
    // with a comment (e.g. the commit ID attached by git archive).
    let start = data.len().saturating_sub(65535 + 22);
    let pos = (start..=data.len() - 22)
        .rev()
        .find(|&p| &data[p..p + 4] == b"PK\x05\x06" && p + 22 + u16le(data, p + 20) == data.len())
        .ok_or(BAD)?;
    let tail = &data[pos..];
    let count = u16le(tail, 10);
    let directory = u32le(tail, 16);
    let length = u32le(tail, 12);
    if count > 4096 || length > 4 * MIB {
        return Err(TOO_LARGE);
    }
    if count == 0
        || count != u16le(tail, 8)
        || u32le(tail, 4) != 0
        || length + directory != pos as u64
        || length < 46 * count as u64
        || (pos >= 20 && &data[pos - 20..pos - 16] == b"PK\x06\x07")
    {
        return Err(BAD);
    }
    let mut zip = ZipArchive::new(Cursor::new(data)).map_err(|_| BAD)?;
    if zip.offset() != 0 || zip.len() != count || zip.central_directory_start() != directory {
        return Err(BAD);
    }
    zip.validate_header_consistency().map_err(|_| BAD)?;
    Ok(zip)
}

#[derive(Default)]
struct Members {
    // Track spelling of implicit directories too. "a" and "A/b" must
    // not coexist even when no explicit directory entry was supplied.
    paths: BTreeMap<String, (String, bool)>,
    seen: BTreeSet<String>,
    files: BTreeMap<String, usize>,
    tops: BTreeSet<String>,
    path_bytes: usize,
}
impl Members {
    fn add(&mut self, raw: &str, dir: bool, index: usize) -> Result<()> {
        let name = raw.strip_suffix('/').unwrap_or(raw);
        if dir != raw.ends_with('/')
            || name.is_empty()
            || name.len() > 1024
            || name.contains(['\\', ':'])
            || name.chars().any(char::is_control)
            || !self.seen.insert(name.to_owned())
        {
            return Err(BAD);
        }
        let mut pos = 0;
        for (depth, part) in name.split('/').enumerate() {
            if depth >= 32 || part.is_empty() || part.ends_with(['.', ' ']) || part.len() > 255 {
                return Err(BAD);
            }
            if depth == 0 {
                self.tops.insert(part.to_owned());
            }
            pos += part.len();
            let path = &name[..pos];
            self.path_bytes += pos;
            if self.path_bytes > 8 * 1024 * 1024 {
                return Err(TOO_LARGE);
            }
            let directory = pos != name.len() || dir;
            let spelling = self
                .paths
                .entry(path.to_lowercase())
                .or_insert_with(|| (path.to_owned(), directory));
            if spelling.0 != path || spelling.1 != directory {
                return Err(BAD);
            }
            pos += 1;
        }
        if !dir {
            self.files.insert(name.to_owned(), index);
        }
        Ok(())
    }
    fn source(&self, required: &str) -> Result<String> {
        let prefix = if MANIFESTS.iter().any(|&m| self.files.contains_key(m)) {
            String::new()
        } else if self.tops.len() == 1 {
            format!("{}/", self.tops.first().unwrap())
        } else {
            return Err(MANIFEST);
        };
        if !self.files.contains_key(&format!("{prefix}{required}"))
            || MANIFESTS
                .iter()
                .any(|&m| m != required && self.files.contains_key(&format!("{prefix}{m}")))
        {
            return Err(MANIFEST);
        }
        Ok(prefix)
    }
}

fn validate(data: &[u8], zip: &mut Zip<'_>) -> Result<Members> {
    let mut paths = Members::default();
    let mut spans = Vec::with_capacity(zip.len());
    let mut total = 0_u64;
    let directory = zip.central_directory_start();
    for i in 0..zip.len() {
        let descriptor = zip
            .by_index_with_data_descriptor(i)
            .map_err(|_| BAD)?
            .data_descriptor()
            .is_some();
        let f = zip.by_index_raw(i).map_err(|_| BAD)?;
        let name = std::str::from_utf8(f.name_raw()).map_err(|_| BAD)?;
        let dir = f.is_dir();
        let kind = f.unix_mode().unwrap_or_default() & 0o170000;
        let size = f.size();
        let packed = f.compressed_size();
        if f.encrypted()
            || f.is_symlink()
            || (kind != 0 && kind != if dir { 0o040000 } else { 0o100000 })
            || (dir && (size != 0 || f.crc32() != 0))
            || !matches!(
                f.compression(),
                CompressionMethod::Stored | CompressionMethod::Deflated
            )
            || (f.compression() == CompressionMethod::Stored && packed != size)
        {
            return Err(BAD);
        }
        total = total.checked_add(size).ok_or(TOO_LARGE)?;
        if size > MAX || total > 128 * MIB || size > packed.saturating_mul(256).saturating_add(MIB)
        {
            return Err(TOO_LARGE);
        }
        paths.add(name, dir, i)?;
        let mut end = f.data_start().ok_or(BAD)?.checked_add(packed).ok_or(BAD)?;
        if end > directory {
            return Err(BAD);
        }
        if descriptor {
            let d = &data[end as usize..directory as usize];
            let off = if d.starts_with(b"PK\x07\x08") { 4 } else { 0 };
            if d.len() < off + 12
                || u32le(d, off) != u64::from(f.crc32())
                || u32le(d, off + 4) != packed
                || u32le(d, off + 8) != size
            {
                return Err(BAD);
            }
            end += (off + 12) as u64;
        }
        spans.push((f.header_start(), end));
    }
    spans.sort_unstable();
    let mut cursor = 0;
    for (offset, end) in spans {
        if offset != cursor || end <= offset {
            return Err(BAD);
        }
        cursor = end;
    }
    if cursor != directory {
        return Err(BAD);
    }
    Ok(paths)
}

struct Sources {
    manifest: String,
    entry: String,
    locale: String,
    digest: String,
}
pub(super) fn load(file: File) -> Result<(Code, String)> {
    let source = package(file, "plugin.json", "index.js", SCRIPT_LIMIT, &LOCALES)?;
    Ok((
        Code {
            manifest: source.manifest,
            js: source.entry,
            locale: source.locale,
        },
        source.digest,
    ))
}
pub(super) fn theme(file: File, limit: u64) -> Result<(String, String)> {
    let source = package(file, "theme.json", "theme.css", limit, &[])?;
    Ok((source.manifest, source.entry))
}
fn package(
    file: File,
    manifest_name: &str,
    entry_name: &str,
    limit: u64,
    locales: &[&str],
) -> Result<Sources> {
    let meta = file.metadata()?;
    if !meta.is_file() || meta.len() < 22 {
        return Err(BAD);
    }
    if meta.len() > MAX {
        return Err(TOO_LARGE);
    }
    let mut data = Vec::with_capacity(meta.len() as usize);
    file.take(MAX + 1).read_to_end(&mut data)?;
    if data.len() as u64 != meta.len() {
        return Err(BAD);
    }
    let mut zip = open(&data)?;
    let paths = validate(&data, &mut zip)?;
    let prefix = paths.source(manifest_name)?;
    let index = |name: &str| paths.files.get(&format!("{prefix}{name}")).copied();
    let manifest = index(manifest_name).ok_or(MANIFEST)?;
    let entry = index(entry_name).ok_or(MANIFEST)?;
    let language = locales
        .iter()
        .find_map(|name| index(&format!("i18n/{name}")));
    let mut code = Sources {
        digest: format!("{:x}", Sha256::digest(&data)),
        manifest: String::new(),
        entry: String::new(),
        locale: String::new(),
    };
    for i in 0..zip.len() {
        let f = zip.by_index(i).map_err(|_| BAD)?;
        let size = f.size();
        let mut reader = f.take(size + 1);
        let target = if i == manifest {
            Some((&mut code.manifest, MANIFEST_LIMIT))
        } else if i == entry {
            Some((&mut code.entry, limit))
        } else if Some(i) == language {
            Some((&mut code.locale, LOCALE_LIMIT))
        } else {
            None
        };
        // Read through EOF so the ZIP reader verifies each CRC. Discard
        // unrelated assets and never follow paths from the manifest.
        let actual = if let Some((out, bound)) = target {
            if size > bound {
                return Err(TOO_LARGE);
            }
            reader.read_to_string(out).map_err(|_| BAD)? as u64
        } else {
            io::copy(&mut reader, &mut io::sink()).map_err(|_| BAD)?
        };
        if actual != size {
            return Err(BAD);
        }
    }
    if language.is_none() {
        code.locale = "{}".into();
    }
    Ok(code)
}
