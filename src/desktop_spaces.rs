//! Opening a space starts this executable with a single validated option.
//! The child reports readiness after SQLite has opened, or after an existing
//! process has accepted the activation. No shell or arbitrary executable.
use obobsang::{
    Error, Result,
    spaces::{Space, Target},
};
use std::{
    io::{BufRead, BufReader, Write},
    process::{Command, Stdio},
    sync::mpsc,
    time::Duration,
};

const READY: &str = "OBOBSANG_SPACE_READY";
const FAILED: Error = Error::Invalid("工作空间打开失败。请检查本地数据目录和可用磁盘空间。");

pub fn announce() {
    if let Ok(token) = std::env::var(READY)
        && token.len() == 32
        && token.bytes().all(|c| c.is_ascii_hexdigit())
    {
        let _ = writeln!(std::io::stdout().lock(), "obobsang-ready {token}");
    }
}

pub fn launch(
    space: &Space,
    id: Option<String>,
    name: Option<String>,
    path: Option<String>,
) -> Result<()> {
    let target = match (id, name, path) {
        (Some(id), None, None) => Target::Existing(id),
        (None, Some(name), None) => Target::Existing(space.create(&name)?.id),
        (None, None, Some(path)) => Target::Source(path.into()),
        _ => return Err(Error::Invalid("请指定一项工作空间操作")),
    };
    let next = space.open(target)?;
    let token = uuid::Uuid::new_v4().simple().to_string();
    let mut child = Command::new(std::env::current_exe()?)
        .arg(next.argument())
        .env(READY, &token)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()?;
    let output = child.stdout.take().ok_or(FAILED)?;
    let (send, recv) = mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let mut lines = BufReader::new(output);
        let mut line = String::new();
        let expected = format!("obobsang-ready {token}");
        loop {
            line.clear();
            if lines.read_line(&mut line).unwrap_or(0) == 0 {
                break;
            }
            if line.trim_end() == expected {
                let _ = send.send(());
                // Keep stdout usable for the lifetime of the child.
                let _ = std::io::copy(&mut lines, &mut std::io::sink());
                break;
            }
        }
        drop(send);
        let _ = child.wait();
    });
    match recv.recv_timeout(Duration::from_secs(12)) {
        Ok(()) => Ok(()),
        Err(mpsc::RecvTimeoutError::Timeout) => Err(Error::Invalid(
            "尚未收到工作空间的启动确认，请查看新窗口后再试。",
        )),
        Err(_) => Err(FAILED),
    }
}
