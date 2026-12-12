//! Explicit one-shot transfers. Work runs on a blocking task without a Store
//! handle. Credentials are never part of the profile, result, or launch args.
#[cfg(target_os = "linux")]
use obobsang::repository::{automatic, merge};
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
#[serde(tag = "provider", rename_all = "snake_case", deny_unknown_fields)]
pub enum Site {
    Webdav {
        endpoint: String,
        directory: String,
        username: Secret,
        password: Secret,
    },
    S3 {
        endpoint: String,
        region: String,
        bucket: String,
        path_style: bool,
        access_key: Secret,
        secret_key: Secret,
        session_token: Option<Secret>,
    },
}

impl Site {
    fn connect(&self) -> Result<Remote> {
        match self {
            Site::Webdav {
                endpoint,
                directory,
                username,
                password,
            } => Remote::new(endpoint, directory, &username.0, &password.0),
            Site::S3 {
                endpoint,
                region,
                bucket,
                path_style,
                access_key,
                secret_key,
                session_token,
            } => obobsang::repository::s3::Remote::new(
                endpoint,
                region,
                bucket,
                *path_style,
                &access_key.0,
                &secret_key.0,
                session_token.as_ref().map(|token| token.0.as_str()),
            )
            .map(Into::into),
        }
    }
}

/// The only long-lived transfer owns a separate read-only database connection.
/// The WebView never receives credentials back from an active worker.
#[cfg(target_os = "linux")]
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Automatic {
    Status,
    Preview {
        site: Site,
        key: Secret,
        expected: String,
        book: i64,
        minutes: u64,
    },
    Control {
        control: automatic::Control,
    },
}

#[cfg(target_os = "linux")]
impl Automatic {
    pub fn execute(self, service: &automatic::Service) -> Result<Value> {
        Ok(json!(match self {
            Self::Status => service.status(),
            Self::Control { control } => service.control(control)?,
            Self::Preview {
                site,
                mut key,
                expected,
                book,
                minutes,
            } => service.preview(
                book,
                minutes,
                site.connect()?,
                zeroize::Zeroizing::new(std::mem::take(&mut key.0)),
                expected,
            )?,
        }))
    }
}

#[cfg(target_os = "linux")]
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Repositories {
    base: PathBuf,
    local: PathBuf,
    cloud: PathBuf,
    key: Secret,
}

#[cfg(target_os = "linux")]
impl Repositories {
    fn roots(&self) -> Result<(&Path, &Path, &Path, &str)> {
        Ok((
            absolute(&self.base)?,
            absolute(&self.local)?,
            absolute(&self.cloud)?,
            &self.key.0,
        ))
    }
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    Supported,
    #[cfg(target_os = "linux")]
    EncryptedEditor,
    #[cfg(target_os = "linux")]
    ReviewMerge {
        sources: Repositories,
    },
    #[cfg(target_os = "linux")]
    CompareMerge {
        sources: Repositories,
        token: String,
        path: String,
    },
    #[cfg(target_os = "linux")]
    ApplyMerge {
        sources: Repositories,
        token: String,
        choices: Vec<merge::Choice>,
    },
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
            json!({"automatic": cfg!(target_os="linux"),"encrypted_editor":cfg!(target_os="linux"),"notebooks":cfg!(target_os="linux"), "downloads":cfg!(target_os="linux"), "merge":cfg!(target_os="linux")}),
        );
    }
    let _guard = BUSY
        .try_lock()
        .map_err(|_| Error::Invalid("另一项传输正在进行，请稍后重试"))?;
    Ok(match request {
        Request::Supported => unreachable!(),
        #[cfg(target_os = "linux")]
        Request::EncryptedEditor => {
            crate::encrypted_editor::launch()?;
            Value::Null
        }
        #[cfg(target_os = "linux")]
        Request::ReviewMerge { sources } => {
            let (base, local, cloud, key) = sources.roots()?;
            let plan = merge::preview(base, local, cloud, key)?;
            // Limit the desktop IPC payload independently of the repository
            // scanner. The CLI supports larger previews without a WebView.
            let lengths = plan
                .changes
                .iter()
                .map(|change| {
                    let versions = [&change.base, &change.local, &change.cloud];
                    change.path.len()
                        + versions
                            .into_iter()
                            .flatten()
                            .map(|v| v.path.len())
                            .sum::<usize>()
                        + change.related.iter().map(String::len).sum::<usize>()
                })
                .sum::<usize>();
            if plan.changes.len() > 10000 || lengths > 4 << 20 {
                return Err(Error::Invalid(
                    "变更列表过大，请使用命令行 repo-merge-preview 分析仓库",
                ));
            }
            json!(plan)
        }
        #[cfg(target_os = "linux")]
        Request::CompareMerge {
            sources,
            token,
            path,
        } => {
            let (base, local, cloud, key) = sources.roots()?;
            json!(merge::compare(base, local, cloud, key, &token, &path)?)
        }
        #[cfg(target_os = "linux")]
        Request::ApplyMerge {
            sources,
            token,
            choices,
        } => {
            let (base, local, cloud, key) = sources.roots()?;
            let output = destination(_profile, "repositories")?;
            json!(merge::apply(
                base, local, cloud, &output, key, &token, choices
            )?)
        }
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

#[cfg(target_os = "linux")]
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Update {
    Pair {
        request: Box<Pair>,
    },
    Agree {
        site: Site,
        key: Secret,
        book: i64,
    },
    Review {
        site: Site,
        key: Secret,
        book: i64,
        base: PathBuf,
    },
    Compare {
        token: String,
        path: String,
    },
    Prepare {
        token: String,
        choices: Vec<merge::Choice>,
    },
    Copy {
        confirmation: String,
    },
    Apply {
        confirmation: String,
        saved: bool,
    },
    ApplyChanges {
        confirmation: String,
        effects: Vec<automatic::pull::Effect>,
        saved: bool,
    },
    Undo {
        token: String,
        saved: bool,
    },
    Close,
}

#[cfg(target_os = "linux")]
impl Update {
    pub fn execute(
        self,
        service: &automatic::Service,
        store: &Mutex<obobsang::Store>,
        single: impl Fn() -> bool,
    ) -> Result<Value> {
        let writer = || {
            store
                .try_lock()
                .map_err(|_| Error::Invalid("当前笔记仍在保存或正在执行其他操作，请稍后再试"))
        };
        Ok(match self {
            Self::Pair { request } => request.execute(service, store, single)?,
            Self::Agree {
                site,
                mut key,
                book,
            } => json!(service.agree_update(
                book,
                site.connect()?,
                zeroize::Zeroizing::new(std::mem::take(&mut key.0))
            )?),
            Self::Review {
                site,
                mut key,
                book,
                base,
            } => json!(service.check_updates(
                book,
                absolute(&base)?,
                site.connect()?,
                zeroize::Zeroizing::new(std::mem::take(&mut key.0))
            )?),
            Self::Compare { token, path } => json!(service.compare_update(&token, &path)?),
            Self::Prepare { token, choices } => json!(service.prepare_update(&token, choices)?),
            Self::Copy { confirmation } => json!(service.finish_update(&confirmation, None)?),
            Self::Apply {
                confirmation,
                saved,
            } => {
                if !saved || !single() {
                    return Err(Error::Invalid("请先保存草稿并关闭其他编辑窗口"));
                }
                let db = writer()?;
                json!(service.finish_update(&confirmation, Some((&*db, &single)))?)
            }
            Self::ApplyChanges {
                confirmation,
                effects,
                saved,
            } => {
                if !saved || !single() {
                    return Err(Error::Invalid("请先保存草稿并关闭其他编辑窗口"));
                }
                let db = writer()?;
                json!(service.finish_changes(&confirmation, &effects, &db, single)?)
            }
            Self::Undo { token, saved } => {
                if !saved || !single() {
                    return Err(Error::Invalid("请先保存草稿并关闭其他编辑窗口"));
                }
                json!(service.undo_update(&token, &*writer()?, single)?)
            }
            Self::Close => {
                service.close_updates();
                Value::Null
            }
        })
    }
}

/// Separate IPC namespace: a backup confirmation cannot arm two-way writes.
#[cfg(target_os = "linux")]
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Pair {
    Status,
    History,
    Preview {
        site: Site,
        key: Secret,
        book: i64,
        minutes: u64,
        saved: bool,
    },
    Confirm {
        session: String,
        confirmation: String,
        inbound: bool,
        outbound: bool,
        saved: bool,
    },
    Probe {
        session: String,
        saved: bool,
    },
    Step {
        session: String,
        request: String,
        saved: bool,
    },
    Stop {
        session: String,
    },
    Undo {
        session: String,
        token: String,
        saved: bool,
    },
}
#[cfg(target_os = "linux")]
impl Pair {
    fn execute(
        self,
        service: &automatic::Service,
        store: &Mutex<obobsang::Store>,
        single: impl Fn() -> bool,
    ) -> Result<Value> {
        let ready = |session: &str, saved: bool| {
            if !saved || !single() {
                let _ = service.pair_stop(session);
                return Err(Error::Invalid(
                    "请先保存草稿并关闭其他编辑窗口，双向自动同步已停止",
                ));
            }
            Ok(())
        };
        let writer = |session: &str| {
            store.try_lock().map_err(|_| {
                let _ = service.pair_stop(session);
                Error::Invalid("笔记正在保存或处理，双向自动同步已停止，请重新核对")
            })
        };
        Ok(match self {
            Self::Status => json!(service.pair_status()),
            Self::History => json!(service.pair_history()?),
            Self::Preview {
                site,
                mut key,
                book,
                minutes,
                saved,
            } => {
                ready("", saved)?;
                json!(service.pair_preview(
                    book,
                    minutes,
                    site.connect()?,
                    zeroize::Zeroizing::new(std::mem::take(&mut key.0))
                )?)
            }
            Self::Confirm {
                session,
                confirmation,
                inbound,
                outbound,
                saved,
            } => {
                if !inbound || !outbound {
                    return Err(Error::Invalid("请核对接收和发布两项授权"));
                }
                ready(&session, saved)?;
                json!(service.pair_confirm(&session, &confirmation, single)?)
            }
            Self::Probe { session, saved } => {
                ready(&session, saved)?;
                json!(service.pair_probe(&session)?)
            }
            Self::Step {
                session,
                request,
                saved,
            } => {
                ready(&session, saved)?;
                let db = writer(&session)?;
                json!(service.pair_step(&session, &request, &db, single)?)
            }
            Self::Stop { session } => json!(service.pair_stop(&session)?),
            Self::Undo {
                session,
                token,
                saved,
            } => {
                ready(&session, saved)?;
                let db = writer(&session)?;
                json!(service.pair_undo(&session, &token, &db, single)?)
            }
        })
    }
}
