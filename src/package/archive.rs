//! Strict, single-volume subset used by the native SY exporter. Never pass an
//! archive path to a general-purpose extractor or preserve filesystem modes.
use crate::{Error, Result};
use std::{
    collections::HashMap,
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom, Write},
    path::Path,
};
use tempfile::NamedTempFile;
use zip::{CompressionMethod, ZipArchive, ZipWriter, write::SimpleFileOptions};

const BAD: Error = Error::Invalid("无效或不支持的思源 ZIP 包，请使用原版单本或文档导出");
const LIMIT: Error = Error::Invalid("压缩包的文件数量、体积、路径长度或压缩比超限");
const PATH: Error = Error::Invalid("压缩包路径不安全、重复或大小写冲突");
const MIB: u64 = 1024 * 1024;
pub(super) const COUNT: usize = 32768;
const DIRECTORY: u64 = 8 * MIB;
const TOTAL: u64 = 1024 * MIB;
const MAX_ZIP: u64 = TOTAL + 32 * MIB;
const FILE: u64 = 256 * MIB;

pub(super) fn component(s: &str) -> bool {
    let stem = s
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    !s.is_empty()
        && s.len() <= 255
        && !s.ends_with([' ', '.'])
        && !s.contains(['\\', ':', '/', '<', '>', '"', '?', '*', '|'])
        && !s.contains(char::is_control)
        && !matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        )
        && !((stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.len() == 4
            && stem.as_bytes()[3].is_ascii_digit())
}

#[derive(Default)]
struct Limits {
    count: usize,
    total: u64,
    directory: u64,
    prefix_bytes: usize,
    names: HashMap<String, (String, bool, bool)>,
}

impl Limits {
    fn add(&mut self, name: &str, dir: bool, size: u64) -> Result<()> {
        self.count += 1;
        self.directory += name.len() as u64 + 64;
        if self.count > COUNT
            || self.directory > DIRECTORY
            || name.len() > 3600
            || size > FILE
            || self.total > TOTAL - size
        {
            return Err(LIMIT);
        }
        self.total += size;
        let path = if dir {
            name.strip_suffix('/').ok_or(PATH)?
        } else {
            name
        };
        for (n, part) in path.split('/').enumerate() {
            if n > 131 || !component(part) {
                return Err(PATH);
            }
        }
        // Also track implicit parent directories, e.g. assets/X and Assets/Y.
        let mut prefix = path;
        loop {
            let explicit = prefix == path;
            let directory = dir || !explicit;
            let key = prefix.to_lowercase();
            if let Some((actual, is_dir, listed)) = self.names.get_mut(&key) {
                if actual != prefix || !directory || !*is_dir || (*listed && explicit) {
                    return Err(PATH);
                }
                *listed |= explicit;
                break;
            }
            // A deep path should not amplify into unbounded parent strings.
            self.prefix_bytes += prefix.len() + key.len();
            if self.names.len() >= COUNT * 3 || self.prefix_bytes > 32 * 1024 * 1024 {
                return Err(LIMIT);
            }
            self.names.insert(key, (prefix.into(), directory, explicit));
            let Some((parent, _)) = prefix.rsplit_once('/') else {
                break;
            };
            prefix = parent;
        }
        Ok(())
    }
}

fn word(buf: &[u8], i: usize) -> u16 {
    u16::from_le_bytes([buf[i], buf[i + 1]])
}
fn long(buf: &[u8], i: usize) -> u64 {
    u32::from_le_bytes(buf[i..i + 4].try_into().unwrap()).into()
}

// Bound the central directory before asking the ZIP reader to allocate its index.
// Original archives have no ZIP64 trailer, SFX prefix, split volumes or comment.
fn open(path: &Path) -> Result<ZipArchive<File>> {
    let meta = path.symlink_metadata()?;
    if !meta.is_file() || !(22..=MAX_ZIP).contains(&meta.len()) {
        return Err(BAD);
    }
    #[cfg(target_os = "linux")]
    let file = File::from(
        rustix::fs::open(
            path,
            rustix::fs::OFlags::RDONLY
                | rustix::fs::OFlags::NOFOLLOW
                | rustix::fs::OFlags::NONBLOCK
                | rustix::fs::OFlags::CLOEXEC,
            rustix::fs::Mode::empty(),
        )
        .map_err(io::Error::from)?,
    );
    #[cfg(not(target_os = "linux"))]
    let file = File::open(path)?;
    if !file.metadata()?.is_file() {
        return Err(BAD);
    }
    // Immutable staging prevents the source changing between validation and read.
    let mut staged = tempfile::tempfile()?;
    let len = io::copy(&mut file.take(MAX_ZIP + 1), &mut staged)?;
    if len != meta.len() {
        return Err(BAD);
    }
    staged.seek(SeekFrom::End(-22))?;
    let mut tail = [0; 22];
    staged.read_exact(&mut tail)?;
    let count = word(&tail, 10) as usize;
    let start = long(&tail, 16);
    let size = long(&tail, 12);
    if &tail[..8] != b"PK\x05\x06\0\0\0\0"
        || word(&tail, 20) != 0
        || word(&tail, 8) as usize != count
        || count == 0
        || count > COUNT
        || size > DIRECTORY
        || start + size + 22 != len
        || size < count as u64 * 46
    {
        return Err(BAD);
    }
    let mut zip = ZipArchive::new(staged).map_err(|_| BAD)?;
    if zip.len() != count || zip.offset() != 0 || zip.central_directory_start() != start {
        return Err(BAD);
    }
    zip.validate_header_consistency().map_err(|_| BAD)?;
    let mut limits = Limits::default();
    let mut spans = Vec::with_capacity(count);
    for i in 0..count {
        let descriptor = zip
            .by_index_with_data_descriptor(i)
            .map_err(|_| BAD)?
            .data_descriptor()
            .is_some();
        let file = zip.by_index_raw(i).map_err(|_| BAD)?;
        let name = std::str::from_utf8(file.name_raw()).map_err(|_| PATH)?;
        let size = file.size();
        let packed = file.compressed_size();
        let dir = file.is_dir();
        let kind = file.unix_mode().unwrap_or_default() & 0o170000;
        if file.encrypted()
            || file.is_symlink()
            || (kind != 0 && kind != if dir { 0o040000 } else { 0o100000 })
            || (dir && (size != 0 || packed != 0 || file.crc32() != 0))
            || !matches!(
                file.compression(),
                CompressionMethod::Stored | CompressionMethod::Deflated
            )
            || (file.compression() == CompressionMethod::Stored && packed != size)
            || size > packed.saturating_mul(256).saturating_add(MIB)
        {
            return Err(BAD);
        }
        limits.add(name, dir, size)?;
        let end = file
            .data_start()
            .ok_or(BAD)?
            .checked_add(packed)
            .ok_or(BAD)?;
        if end > start {
            return Err(BAD);
        }
        spans.push((
            file.header_start(),
            end,
            descriptor,
            file.crc32(),
            packed,
            size,
        ));
    }
    // Also cap aggregate expansion for archives made of many tiny entries.
    if limits.total > len * 256 + 16 * MIB {
        return Err(LIMIT);
    }
    spans.sort_unstable();
    let mut input = zip.into_inner();
    let mut cursor = 0;
    for (offset, end, descriptor, crc, packed, size) in spans {
        if offset != cursor {
            return Err(BAD);
        }
        cursor = end;
        if descriptor {
            // Go emits a signed 32-bit data descriptor after Deflate.
            input.seek(SeekFrom::Start(end))?;
            let mut d = [0; 16];
            input.read_exact(&mut d)?;
            if &d[..4] != b"PK\x07\x08"
                || long(&d, 4) != u64::from(crc)
                || long(&d, 8) != packed
                || long(&d, 12) != size
            {
                return Err(BAD);
            }
            cursor += 16;
        }
    }
    if cursor != start {
        return Err(BAD);
    }
    ZipArchive::new(input).map_err(|_| BAD)
}

// "book" is private staging; it is replaced with the notebook ID after validation.
pub(super) fn unpack(path: &Path, data: &Path) -> Result<String> {
    let mut zip = open(path)?;
    let mut root = None;
    for i in 0..zip.len() {
        let file = zip.by_index(i).map_err(|_| BAD)?;
        let name = std::str::from_utf8(file.name_raw()).map_err(|_| PATH)?;
        let (folder, rel) = name.split_once('/').ok_or(PATH)?;
        if root.get_or_insert_with(|| folder.to_owned()) != folder {
            return Err(BAD);
        }
        if file.is_dir() {
            continue;
        }
        // Native import treats every .sy in the tree as a document.
        let target = match rel {
            _ if rel.ends_with(".sy") => {
                if !rel[..rel.len() - 3].split('/').all(crate::api::valid) {
                    return Err(PATH);
                }
                data.join("book").join(rel)
            }
            ".siyuan/conf.json" | ".siyuan/sort.json" | ".siyuan/boxDoc.json" => {
                data.join("book").join(rel)
            }
            _ if rel.starts_with("assets/")
                || rel
                    .strip_prefix("storage/av/")
                    .and_then(|s| s.strip_suffix(".json"))
                    .is_some_and(crate::api::valid)
                || rel.starts_with("storage/riff/")
                || rel.starts_with("emojis/") =>
            {
                data.join(rel)
            }
            _ => {
                return Err(Error::Invalid(
                    "包含不支持的条目，请选择单笔记本或文档 .sy.zip 包",
                ));
            }
        };
        fs::create_dir_all(target.parent().ok_or(PATH)?)?;
        let size = file.size();
        let av = rel
            .strip_prefix("storage/av/")
            .and_then(|s| s.strip_suffix(".json"))
            .map(str::to_owned);
        if (rel.ends_with(".sy") && size > crate::siyuan::MAX_DOCUMENT_BYTES as u64)
            || (av.is_some() && size > 64 * MIB)
            || (rel.starts_with(".siyuan/") && size > 16 * MIB)
        {
            return Err(LIMIT);
        }
        let mut output = File::create_new(&target)?;
        if io::copy(&mut file.take(size + 1), &mut output)? != size {
            return Err(BAD);
        }
        drop(output);
        if let Some(id) = av
            && super::object(&crate::workspace::read(&target, 64 * MIB)?)?["id"] != id
        {
            return Err(Error::Invalid("思源数据库 ID 与压缩包内路径不一致"));
        }
    }
    root.ok_or(BAD)
}

pub(super) struct Output {
    limits: Limits,
    folder: String,
    zip: ZipWriter<NamedTempFile>,
}
impl Output {
    pub(super) fn new(path: &Path, name: &str) -> Result<Self> {
        if !path.is_absolute() || path.try_exists()? {
            return Err(Error::Invalid("请使用尚不存在的绝对路径"));
        }
        let dir = path.parent().ok_or(PATH)?;
        if !dir.symlink_metadata()?.is_dir() {
            return Err(PATH);
        }
        let folder = if component(name) && !(name.starts_with("data-20") && name.len() == 19) {
            name
        } else {
            "SiYuan"
        };
        Ok(Self {
            limits: Limits::default(),
            folder: folder.to_owned(),
            zip: ZipWriter::new(NamedTempFile::new_in(dir)?),
        })
    }
    pub(super) fn add(&mut self, rel: &str, bytes: &[u8]) -> Result<()> {
        let name = format!("{}/{rel}", self.folder);
        self.limits.add(&name, false, bytes.len() as u64)?;
        // Large attachments are usually already compressed. Store them verbatim
        // to bound CPU and guarantee our own exports meet the expansion policy.
        let method = if bytes.len() as u64 > MIB {
            CompressionMethod::Stored
        } else {
            CompressionMethod::Deflated
        };
        self.zip
            .start_file(
                name,
                SimpleFileOptions::default().compression_method(method),
            )
            .map_err(|_| BAD)?;
        self.zip.write_all(bytes)?;
        Ok(())
    }
    pub(super) fn finish(self) -> Result<NamedTempFile> {
        let file = self.zip.finish().map_err(|_| BAD)?;
        let size = file.as_file().metadata()?.len();
        if size > MAX_ZIP || self.limits.total > size * 256 + 16 * MIB {
            return Err(LIMIT);
        }
        file.as_file().sync_all()?;
        Ok(file)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn budgets_apply_to_the_whole_archive_and_implicit_paths() {
        let mut limits = Limits::default();
        for n in 0..4 {
            limits
                .add(&format!("root/assets/{n}"), false, FILE)
                .unwrap();
        }
        assert!(limits.add("root/assets/next", false, 1).is_err());
        assert!(
            Limits::default()
                .add("root/assets/large", false, FILE + 1)
                .is_err()
        );
        let mut limits = Limits {
            count: COUNT,
            ..Default::default()
        };
        assert!(limits.add("root/a", false, 0).is_err());
        let mut limits = Limits::default();
        limits.add("dir/assets/hello", false, 1).unwrap();
        assert!(limits.add("dir/Assets/other", false, 0).is_err());
        assert!(limits.add("dir/assets/hello/more", false, 0).is_err());
        assert!(limits.add("dir/assets/Hello", false, 0).is_err());
    }
}
