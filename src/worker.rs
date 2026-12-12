//! Run a bounded, one-shot JSON exchange with this executable in worker mode.
use crate::{Error, Result};
use serde::{Serialize, de::DeserializeOwned};
use std::{
    io::{self, Read},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

pub(crate) fn invoke<T: Serialize + Send + 'static, O: DeserializeOwned>(
    request: T,
    flag: &str,
    limit: u64,
    message: &'static str,
    timeout: &'static str,
) -> Result<O> {
    let failure = || Error::Invalid(message);
    let mut child = Command::new(std::env::current_exe()?)
        .arg(flag)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut input = child.stdin.take().ok_or(failure())?;
    let output = child.stdout.take().ok_or(failure())?;
    // Read concurrently so a long message cannot block the worker on a full pipe.
    let reader = thread::spawn(move || {
        let mut bytes = Vec::new();
        output.take(limit + 1).read_to_end(&mut bytes)?;
        Ok::<_, io::Error>(bytes)
    });
    let writer = thread::spawn(move || serde_json::to_writer(&mut input, &request));
    let deadline = Instant::now() + Duration::from_secs(3);
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(Error::Invalid(timeout));
        }
        thread::sleep(Duration::from_millis(10));
    };
    let bytes = reader.join().map_err(|_| failure())??;
    writer
        .join()
        .map_err(|_| failure())?
        .map_err(|_| failure())?;
    if !status.success() || bytes.len() as u64 > limit {
        return Err(failure());
    }
    serde_json::from_slice(&bytes).map_err(|_| failure())
}
