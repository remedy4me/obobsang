//! Explicit one-shot transfers. Work runs on a blocking task without a Store
//! handle. Credentials are never part of the profile, result, or launch args.
use obobsang::{Error, Result, repository::webdav::Remote};
use serde::Deserialize;
use serde_json::{Value, json};
#[cfg(target_os = "linux")]
use std::fs;
use std::{
    path::{Path, PathBuf},
    sync::Mutex,
};
use zeroize::Zeroize;

#[derive(Deserialize)]
#[serde(transparent)]
pub struct Secret(String);

impl Drop for Secret {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Site {
    endpoint: String,
    directory: String,
    username: Secret,
    password: Secret,
}

impl Site {
    fn connect(&self) -> Result<Remote> {
        Remote::new(
            &self.endpoint,
            &self.directory,
            &self.username.0,
            &self.password.0,
        )
    }
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    Supported,
    Head {
        site: Site,
    },
    ReviewUpload {
        site: Site,
        source: PathBuf,
        key: Secret,
        expected: String,
    },
    Upload {
        site: Site,
        source: PathBuf,
        key: Secret,
        expected: String,
        confirmation: String,
    },
    #[cfg(target_os = "linux")]
    Download {
        site: Site,
        key: Secret,
        expected: String,
    },
    #[cfg(target_os = "linux")]
    Encrypt {
        source: PathBuf,
        key: Secret,
    },
    #[cfg(target_os = "linux")]
    Decrypt {
        source: PathBuf,
        key: Secret,
        backup: Option<PathBuf>,
    },
}

fn absolute(path: &Path) -> Result<&Path> {
    if !path.is_absolute() || path.as_os_str().len() > 4096 {
        return Err(Error::Invalid("请填写本地绝对路径"));
    }
    Ok(path)
}

#[cfg(target_os = "linux")]
fn destination(profile: &Path, category: &str) -> Result<PathBuf> {
    use std::os::unix::fs::DirBuilderExt;
    let parent = profile.join(category);
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&parent)?;
    if !parent.symlink_metadata()?.is_dir() {
        return Err(Error::Invalid("输出父目录无效"));
    }
    Ok(parent.join(uuid::Uuid::new_v4().to_string()))
}

pub fn execute(request: Request, _profile: &Path) -> Result<Value> {
    static BUSY: Mutex<()> = Mutex::new(());
    if matches!(request, Request::Supported) {
        return Ok(
            json!({"notebooks":cfg!(target_os="linux"), "downloads":cfg!(target_os="linux")}),
        );
    }
    let _guard = BUSY
        .try_lock()
        .map_err(|_| Error::Invalid("另一项传输正在进行，请稍后重试"))?;
    Ok(match request {
        Request::Supported => unreachable!(),
        Request::Head { site } => json!(site.connect()?.head()?),
        Request::ReviewUpload {
            site,
            source,
            key,
            expected,
        } => {
            json!(
                site.connect()?
                    .review_upload(absolute(&source)?, &key.0, &expected)?
            )
        }
        Request::Upload {
            site,
            source,
            key,
            expected,
            confirmation,
        } => {
            let remote = site.connect()?;
            let report =
                remote.push_checked(absolute(&source)?, &key.0, &expected, &confirmation)?;
            // A concurrent later upload or a failed read cannot undo this commit.
            let token = remote
                .head()
                .ok()
                .filter(|head| head.latest.as_ref() == Some(&report.latest))
                .map(|head| head.token);
            json!({"report":report, "token":token})
        }
        #[cfg(target_os = "linux")]
        Request::Download {
            site,
            key,
            expected,
        } => {
            let remote = site.connect()?;
            let path = destination(_profile, "repositories")?;
            let head = remote.pull_checked(&path, &key.0, &expected)?;
            json!({"head":head, "path":path})
        }
        #[cfg(target_os = "linux")]
        Request::Encrypt { source, key } => {
            let path = destination(_profile, "encrypted")?;
            let report = obobsang::encrypted_notebook::encrypt(absolute(&source)?, &path, &key.0)?;
            json!({"report":report,"path":path})
        }
        #[cfg(target_os = "linux")]
        Request::Decrypt {
            source,
            key,
            backup,
        } => {
            let backup = backup.as_deref().map(absolute).transpose()?;
            let path = destination(_profile, "restored")?;
            let report =
                obobsang::encrypted_notebook::decrypt(absolute(&source)?, &path, &key.0, backup)?;
            json!({"report":report,"path":path})
        }
    })
}
