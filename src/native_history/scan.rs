// Open directories relative to pinned descriptors. No symlink traversal, path
// from an imported document, recursive scan of assets, or native history DB.
use super::{Batch, OPS, Report, SCOPE, Snapshot, Source, TOO_MUCH, encrypted, parse, valid};
use crate::{
    Error, Result,
    encrypted_notebook::paths::{child, directory},
};
use chrono::NaiveDateTime;
use rustix::fs::{Dir, FileType};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs::File,
    io::Read,
    os::{fd::AsRawFd, unix::fs::MetadataExt},
    path::{Component, Path},
};

const BAD_PATH: Error =
    Error::Invalid("请使用原导入工作空间或其 history 目录的绝对路径，禁止链接和特殊文件");
const CHANGED: Error = Error::Invalid("导入期间历史文件发生变化，请重新读取");
struct Scan {
    batch: Batch,
    entries: usize,
    files: usize,
    bytes: u64,
}
fn bytes(file: File, limit: u64) -> Result<Vec<u8>> {
    let meta = file.metadata()?;
    if meta.len() > limit {
        return Err(TOO_MUCH);
    }
    let mut raw = Vec::with_capacity(meta.len() as usize);
    (&file).take(meta.len() + 1).read_to_end(&mut raw)?;
    let final_meta = file.metadata()?;
    if raw.len() as u64 != meta.len()
        || meta.len() != final_meta.len()
        || (meta.ctime(), meta.ctime_nsec()) != (final_meta.ctime(), final_meta.ctime_nsec())
    {
        return Err(CHANGED);
    }
    Ok(raw)
}
fn optional(dir: &File, name: &str, is_dir: bool) -> Result<Option<File>> {
    match child(dir, name, is_dir) {
        Ok(file) => Ok(Some(file)),
        Err(Error::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(BAD_PATH),
    }
}
fn config_encrypted(dir: &File, required: bool, total: &mut u64) -> Result<bool> {
    if let Some(settings) = optional(dir, ".siyuan", true)?
        && let Some(config) = optional(&settings, "conf.json", false)?
    {
        let raw = bytes(config, 1048576)?;
        *total += raw.len() as u64;
        if *total > 96 * 1024 * 1024 {
            return Err(TOO_MUCH);
        }
        return encrypted(&raw);
    }
    if required {
        return Err(SCOPE);
    }
    Ok(false)
}
fn bucket(name: &str) -> Option<(String, &str)> {
    let (stamp, op) = name.rsplit_once('-')?;
    if stamp.len() != 17 || !OPS.contains(&op) {
        return None;
    }
    let time = NaiveDateTime::parse_from_str(stamp, "%Y-%m-%d-%H%M%S").ok()?;
    if time.format("%Y-%m-%d-%H%M%S").to_string() != stamp || stamp.ends_with("60") {
        return None;
    }
    Some((time.format("%Y-%m-%d %H:%M:%S").to_string(), op))
}
fn names(dir: &File, total: &mut usize) -> Result<Vec<(String, FileType)>> {
    let mut out = Vec::new();
    for ent in Dir::read_from(dir).map_err(std::io::Error::from)? {
        let entry = ent.map_err(std::io::Error::from)?;
        *total += 1;
        if *total > 150_000 {
            return Err(TOO_MUCH);
        }
        if let Ok(name) = entry.file_name().to_str()
            && !matches!(name, "." | "..")
        {
            out.push((name.to_owned(), entry.file_type()));
        }
    }
    out.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    Ok(out)
}
impl Scan {
    fn walk(
        &mut self,
        dir: &File,
        path: &str,
        created: &str,
        op: &str,
        seen: &mut HashSet<String>,
    ) -> Result<()> {
        if path.len() > 3000 {
            return Err(BAD_PATH);
        }
        for (name, kind) in names(dir, &mut self.entries)? {
            let rel = format!("{path}/{name}");
            if valid(&name) {
                if kind != FileType::Directory {
                    return Err(BAD_PATH);
                }
                self.walk(&child(dir, &name, true)?, &rel, created, op, seen)?;
                continue;
            }
            let Some(doc) = name.strip_suffix(".sy") else {
                continue;
            };
            if !valid(doc) || doc == self.batch.source.folder {
                self.batch.report.excluded += 1;
                continue;
            }
            if kind != FileType::RegularFile {
                return Err(BAD_PATH);
            }
            if !seen.insert(doc.to_owned()) {
                return Err(Error::Invalid(
                    "同一时间和操作下有重复文档 ID，请检查历史目录",
                ));
            }
            self.files += 1;
            if self.files > 5000 {
                return Err(TOO_MUCH);
            }
            let file = child(dir, &name, false)?;
            let n = file.metadata()?.len();
            if n > crate::siyuan::MAX_DOCUMENT_BYTES as u64 {
                self.batch.report.unsupported += 1;
                continue;
            }
            let data = bytes(file, n)?;
            self.bytes += n;
            if self.bytes > 96 * 1024 * 1024 {
                return Err(TOO_MUCH);
            }
            let Ok(raw) = String::from_utf8(data) else {
                self.batch.report.unsupported += 1;
                continue;
            };
            let Ok(draft) = parse(&raw, doc) else {
                self.batch.report.unsupported += 1;
                continue;
            };
            self.batch.files.push(Snapshot {
                path: rel,
                doc: doc.to_owned(),
                created: created.into(),
                op: op.into(),
                raw,
                draft,
            });
        }
        Ok(())
    }
}

pub(super) fn read(source: Source, path: &Path, from: &str, to: &str) -> Result<Batch> {
    if !path.is_absolute() || path.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(BAD_PATH);
    }
    let base = if path.file_name().is_some_and(|name| name == "history") {
        path.parent().ok_or(BAD_PATH)?
    } else {
        path
    };
    let root = directory(base).map_err(|_| BAD_PATH)?;
    let data = child(&root, "data", true).map_err(|_| BAD_PATH)?;
    let notebook = child(&data, &source.folder, true).map_err(|_| BAD_PATH)?;
    let origin = if source.full { &data } else { &notebook };
    let actual = std::fs::read_link(format!("/proc/self/fd/{}", origin.as_raw_fd()))?;
    if Sha256::digest(actual.as_os_str().as_encoded_bytes())[..] != source.fingerprint {
        return Err(BAD_PATH);
    }
    let mut total = 0;
    if config_encrypted(&notebook, true, &mut total)? {
        return Err(SCOPE);
    }
    let history = child(&root, "history", true).map_err(|_| BAD_PATH)?;
    let mut scan = Scan {
        batch: Batch {
            source,
            report: Report::default(),
            files: Vec::new(),
        },
        entries: 0,
        files: 0,
        bytes: total,
    };
    for (name, kind) in names(&history, &mut scan.entries)? {
        let Some((created, op)) = bucket(&name) else {
            continue;
        };
        let day = &created[..10];
        if day < from || (!to.is_empty() && day > to) {
            continue;
        }
        if kind != FileType::Directory {
            return Err(BAD_PATH);
        }
        let folder = &scan.batch.source.folder;
        let Some(dir) = optional(&child(&history, &name, true)?, folder, true)? else {
            continue;
        };
        if config_encrypted(&dir, false, &mut scan.bytes)? {
            scan.batch.report.encrypted += 1;
            continue;
        }
        scan.walk(
            &dir,
            &format!("{name}/{folder}"),
            &created,
            op,
            &mut HashSet::new(),
        )?;
    }
    Ok(scan.batch)
}
