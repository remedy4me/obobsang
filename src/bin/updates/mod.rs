//! One JSON-lines session over private pipes. Read-only unless the operator
//! explicitly requests the writer and owns the profile's desktop reservation.
use super::{Store, print_json, repository, s3, webdav};
use repository::{automatic::Service, merge::Choice};
use std::{
    ffi::OsStr,
    io::{self, BufRead, Read, Write},
    os::unix::fs::MetadataExt,
    path::Path,
};
use zeroize::Zeroizing;

#[derive(serde::Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum Command {
    Compare {
        token: String,
        path: String,
    },
    Prepare {
        token: String,
        choices: Vec<Choice>,
    },
    Copy {
        confirmation: String,
    },
    Apply {
        confirmation: String,
    },
    ApplyChanges {
        confirmation: String,
        effects: Vec<repository::automatic::pull::Effect>,
    },
    Undo {
        token: String,
    },
    Close,
}

pub(super) fn run(
    provider: &OsStr,
    profile: &Path,
    space: &OsStr,
    book: &OsStr,
    anchor: &Path,
    write: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let space = space
        .to_str()
        .filter(|s| !s.is_empty() && s.len() <= 128 && !s.chars().any(char::is_control))
        .ok_or("工作空间 ID 无效")?;
    let book = book.to_str().ok_or("笔记本编号无效")?.parse::<i64>()?;
    let path = profile.join("notes.sqlite");
    let meta = path.symlink_metadata()?;
    if !profile.is_absolute()
        || profile.canonicalize()? != profile
        || !meta.is_file()
        || meta.nlink() != 1
    {
        return Err("请输入真实的已存在配置目录".into());
    }
    let _claim = write
        .then(|| obobsang::instance::reserve_writer(profile))
        .transpose()
        .map_err(|_| "请先关闭同一工作空间的桌面和其他写入进程")?;
    let (remote, key) = match provider.to_str() {
        Some("webdav") => {
            let (remote, mut input) = webdav()?;
            (remote, Zeroizing::new(std::mem::take(&mut input.key)))
        }
        Some("s3") => {
            let (remote, mut input) = s3()?;
            (
                remote.into(),
                Zeroizing::new(std::mem::take(&mut input.key)),
            )
        }
        _ => return Err("服务必须是 webdav 或 s3".into()),
    };
    if anchor == Path::new("-") {
        if write {
            return Err("首次校验请使用只读 repo-updates".into());
        }
        let service = Service::new(profile.into(), space.into(), space.into());
        return print_json(service.agree_update(book, remote, key)?);
    }
    let writer = write.then(|| Store::open_writer(path)).transpose()?;
    let writer = || {
        writer
            .as_ref()
            .ok_or("请使用明确授权的 repo-updates-write 命令")
    };
    let service = Service::new(profile.into(), space.into(), space.into());
    print_json(service.check_updates(book, anchor, remote, key)?)?;
    let stdin = io::stdin();
    loop {
        io::stdout().flush()?;
        let mut raw = Zeroizing::new(Vec::new());
        const MAX: u64 = 16 << 20;
        let n = stdin.lock().take(MAX + 1).read_until(b'\n', &mut raw)?;
        if n == 0 {
            return Ok(());
        }
        if n as u64 > MAX || raw.last() != Some(&b'\n') {
            return Err("请求过大或未完整发送".into());
        }
        let command = serde_json::from_slice(&raw).map_err(|_| "更新操作 JSON 无效")?;
        match command {
            Command::Compare { token, path } => print_json(service.compare_update(&token, &path)?)?,
            Command::Prepare { token, choices } => {
                print_json(service.prepare_update(&token, choices)?)?
            }
            Command::Copy { confirmation } => {
                return print_json(service.finish_update(&confirmation, None)?);
            }
            Command::Apply { confirmation } => {
                print_json(service.finish_update(&confirmation, Some((writer()?, &|| true)))?)?
            }
            Command::ApplyChanges {
                confirmation,
                effects,
            } => print_json(service.finish_changes(&confirmation, &effects, writer()?, || true)?)?,
            Command::Undo { token } => {
                return print_json(service.undo_update(&token, writer()?, || true)?);
            }
            Command::Close => return Ok(()),
        }
    }
}
