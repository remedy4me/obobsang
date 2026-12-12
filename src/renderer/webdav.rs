//! User-initiated WebDAV transfers. Check and download remain read-only.
//! First publication needs its own reviewed, explicit native confirmation.
//! No automatic synchronization or import into the current workspace.
//! An explicit offline restore creates a separate plaintext copy only.
//! No endpoint, credentials, paths or repository key are accepted from JS.
use serde_json::Value;
use tauri::WebviewWindow;

fn local(window: &WebviewWindow) -> bool {
    window.label() == "renderer" && window.url().is_ok_and(|url| super::window::local(&url))
}

#[tauri::command]
pub(super) async fn renderer_webdav_head(window: WebviewWindow) -> Result<Value, String> {
    execute(window, false).await
}

#[tauri::command]
pub(super) async fn renderer_webdav_pull(window: WebviewWindow) -> Result<Value, String> {
    execute(window, true).await
}

#[tauri::command]
pub(super) async fn renderer_webdav_restore(window: WebviewWindow) -> Result<Value, String> {
    if !local(&window) {
        return Err("窗口不可用".into());
    }
    #[cfg(target_os = "linux")]
    {
        tauri::async_runtime::spawn_blocking(move || linux::restore(&window))
            .await
            .map_err(|_| "离线恢复失败")?
    }
    #[cfg(not(target_os = "linux"))]
    Err("本平台暂不支持离线恢复".into())
}

#[tauri::command]
pub(super) async fn renderer_webdav_publish(window: WebviewWindow) -> Result<Value, String> {
    if !local(&window) {
        return Err("窗口不可用".into());
    }
    #[cfg(target_os = "linux")]
    {
        tauri::async_runtime::spawn_blocking(move || linux::publish(&window))
            .await
            .map_err(|_| "无法确认首次发布结果，请先只读核对远端，勿直接重试。")?
            .map_err(String::from)
    }
    #[cfg(not(target_os = "linux"))]
    Err("本平台暂不支持首次发布 WebDAV 快照".into())
}

async fn execute(window: WebviewWindow, download: bool) -> Result<Value, String> {
    if !local(&window) {
        return Err("窗口不可用".into());
    }
    #[cfg(target_os = "linux")]
    {
        tauri::async_runtime::spawn_blocking(move || linux::check(&window, download))
            .await
            .map_err(|_| "WebDAV 检查失败")?
            .map_err(String::from)
    }
    #[cfg(not(target_os = "linux"))]
    Err(if download {
        "本平台暂不支持原生 WebDAV 下载"
    } else {
        "本平台暂不支持原生 WebDAV 检查"
    }
    .into())
}

#[cfg(target_os = "linux")]
mod linux {
    use super::{Value, WebviewWindow};
    use crate::workspace::{self, Workspaces};
    use gtk::{Dialog, DialogFlags, Entry, Label, ResponseType, prelude::*};
    use obobsang::{
        Error,
        repository::{
            offline,
            webdav::{FIRST_OCCUPIED, FirstUpload, Head, Remote},
        },
    };
    use serde_json::json;
    use std::{
        fs::{self, File},
        io::ErrorKind,
        os::fd::AsRawFd,
        path::{Component, Path, PathBuf},
        sync::{Mutex, mpsc},
    };
    use tauri::Manager;
    use uuid::Uuid;
    use zeroize::Zeroizing;

    // Transport and plaintext recovery must never prompt concurrently.
    static GATE: Mutex<()> = Mutex::new(());
    const RESTORE_FAILED: &str = "无法确认明文副本已恢复，请检查仓库密钥、文件及目标目录。";
    const RESTORE_UNCERTAIN: &str = "已生成明文副本，但无法确认目录已写入磁盘。请在目标目录核对。";
    const UNAVAILABLE: &str = "无法打开 WebDAV 检查窗口";
    const BUSY: &str = "已有 WebDAV 操作在进行，请稍后重试";
    const BAD_FOLDER: &str = "请选择应用配置以外的本地目录，不能使用符号链接";
    const MISSING: &str = "未发现可下载的最新快照，请检查目录和权限";
    const UNCERTAIN: &str = "已下载加密副本，但无法确认目录已写入磁盘。请在目标目录核对。";

    const REVIEW_FAILED: &str = "首次发布预检失败，请核对加密仓库、服务地址和凭据。";
    const PUBLISH_UNCERTAIN: &str = "无法确认首次发布结果，请先只读核对远端，勿直接重试。";

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Purpose {
        Inspect,
        Download,
        FirstUpload,
    }

    struct Access {
        remote: Remote,
        key: Option<Zeroizing<String>>,
        prefix: Option<Zeroizing<String>>,
    }

    // Never forward a URI, server response, transport error or credentials.
    fn message(error: Error) -> &'static str {
        match error {
            Error::Invalid(reason) => reason,
            _ => "无法读取 WebDAV 快照，请检查服务地址、目录和权限",
        }
    }

    fn label(content: &gtk::Box, text: &str) {
        let caption = Label::new(Some(text));
        caption.set_xalign(0.);
        caption.set_line_wrap(true);
        caption.set_line_wrap_mode(gtk::pango::WrapMode::WordChar);
        caption.set_max_width_chars(56);
        content.pack_start(&caption, false, false, 0);
    }

    fn field(content: &gtk::Box, title: &str, hint: &str, limit: i32) -> Entry {
        label(content, title);
        let entry = Entry::new();
        entry.set_placeholder_text(Some(hint));
        // Leave one extra character so an overlong value fails validation
        // instead of silently using a truncated URL or credential.
        entry.set_max_length(limit + 1);
        entry.set_input_hints(gtk::InputHints::NO_SPELLCHECK | gtk::InputHints::NO_EMOJI);
        content.pack_start(&entry, false, false, 0);
        entry
    }

    fn masked(content: &gtk::Box, title: &str, hint: &str) -> Entry {
        let secret = field(content, title, hint, 8192);
        secret.set_visibility(false);
        secret.set_input_purpose(gtk::InputPurpose::Password);
        secret.set_im_module(Some("gtk-im-context-simple"));
        secret.drag_source_unset();
        secret.connect_copy_clipboard(|e| e.stop_signal_emission_by_name("copy-clipboard"));
        secret.connect_cut_clipboard(|e| e.stop_signal_emission_by_name("cut-clipboard"));
        secret
    }

    fn prompt(
        parent: &gtk::ApplicationWindow,
        purpose: Purpose,
    ) -> Result<Option<Access>, &'static str> {
        let (title, accept, explanation) = match purpose {
            Purpose::FirstUpload => (
                "首次发布 WebDAV 加密快照",
                "只读预览",
                "请确认服务器可信，并指定专用目录。预览时仅向下方服务器发送 WebDAV 账号和密码，检查主引用、索引目录和同步锁。仓库密钥只在本机使用。再次明确确认后才会写入远端。",
            ),
            Purpose::Download => (
                "下载 WebDAV 加密快照",
                "选择保存目录…",
                "请确认服务器可信。选择目录并确认后，将从相对目录下的 siyuan/repo 下载最新快照，另存为独立加密仓库。索引元数据可能未加密。只向服务器发送 WebDAV 账号和密码，仓库密钥仅供本机校验。不修改远端或当前笔记。",
            ),
            Purpose::Inspect => (
                "只读检查 WebDAV 快照",
                "只读检查",
                "只向下方服务器发送 WebDAV 账号和密码，请确认地址可信。仅读取相对目录下 siyuan/repo 的最新快照引用和历史索引，不写入、不传输笔记正文，也不需要仓库密钥。",
            ),
        };
        let dialog = Dialog::with_buttons(
            Some(title),
            Some(parent),
            DialogFlags::MODAL | DialogFlags::DESTROY_WITH_PARENT,
            &[
                ("取消", ResponseType::Cancel),
                (accept, ResponseType::Accept),
            ],
        );
        dialog.set_default_size(520, -1);
        let content = dialog.content_area();
        content.set_border_width(16);
        content.set_spacing(8);
        label(&content, explanation);
        let endpoint = field(
            &content,
            "WebDAV 服务地址",
            "https://dav.example.invalid/files",
            2048,
        );
        let directory = field(&content, "相对目录", "例如：同步/笔记", 1024);
        let username = field(&content, "用户名", "WebDAV 用户名", 1024);
        let password = masked(&content, "密码", "WebDAV 专用密码，不是仓库密钥");
        let key = (purpose != Purpose::Inspect)
            .then(|| masked(&content, "仓库密钥或口令", "仅用于本机验证加密快照"));
        key.as_ref()
            .unwrap_or(&password)
            .set_activates_default(true);
        dialog.set_default_response(ResponseType::Accept);
        dialog.show_all();
        endpoint.grab_focus();
        let result = if dialog.run() == ResponseType::Accept {
            // Remote::new only validates and constructs the client. The
            // blocking worker, not the GTK main thread, performs the GETs.
            let input = |entry: &Entry| Zeroizing::new(entry.buffer().text());
            Remote::new(
                &input(&endpoint),
                &input(&directory),
                &input(&username),
                &input(&password),
            )
            .map(|remote| {
                Some(Access {
                    remote,
                    key: key.as_ref().map(input),
                    prefix: (purpose == Purpose::FirstUpload).then(|| input(&directory)),
                })
            })
            .map_err(message)
        } else {
            Ok(None)
        };
        for entry in [endpoint, directory, username, password]
            .into_iter()
            .chain(key)
        {
            entry.set_text("");
        }
        dialog.close();
        result
    }

    fn summary(head: Head) -> Value {
        // A pair of 404s also occurs for a wrong path or hidden resources.
        // It establishes neither authentication nor a verified empty repo.
        let has_latest = head.latest.is_some();
        json!({
            "has_latest": has_latest,
            "indexes": head.indexes,
            "catalog_current": has_latest && head.catalog_current,
        })
    }

    fn outside_profile(root: &Path, path: &Path) -> Result<(), &'static str> {
        if !path.is_absolute()
            || path.starts_with(root)
            || path
                .components()
                .any(|c| c == Component::ParentDir || c.as_os_str() == ".renderer-profiles")
        {
            return Err(BAD_FOLDER);
        }
        Ok(())
    }

    // Pin and check the selected directory before sending any credentials.
    // The repository client opens it again without symlinks and pins it for
    // the whole download, verifying encrypted objects and using NOREPLACE.
    struct Destination {
        dir: File,
        parent: PathBuf,
        name: String,
    }

    impl Destination {
        fn new(root: &Path, parent: PathBuf, id: Uuid) -> Result<Self, &'static str> {
            use rustix::fs::{CWD, Mode, OFlags, ResolveFlags, openat2};
            outside_profile(root, &parent)?;
            let dir = openat2(
                CWD,
                &parent,
                OFlags::DIRECTORY | OFlags::RDONLY | OFlags::CLOEXEC,
                Mode::empty(),
                ResolveFlags::NO_SYMLINKS,
            )
            .map_err(|_| BAD_FOLDER)?
            .into();
            let target = Self {
                dir,
                parent,
                name: format!("obobsang-webdav-{}", id.simple()),
            };
            target.validate()?;
            Ok(target)
        }

        fn same_parent(&self) -> bool {
            fs::read_link(format!("/proc/self/fd/{}", self.dir.as_raw_fd()))
                .as_ref()
                .ok()
                == Some(&self.parent)
        }

        fn validate(&self) -> Result<(), &'static str> {
            if !self.same_parent() {
                return Err(BAD_FOLDER);
            }
            match self.parent.join(&self.name).symlink_metadata() {
                Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
                _ => Err("下载目标已存在或无法访问，未覆盖原文件"),
            }
        }

        fn fetch(
            self,
            head: Head,
            pull: impl FnOnce(&Path, &str) -> obobsang::Result<Head>,
        ) -> Result<Value, &'static str> {
            if head.latest.is_none() {
                return Err(MISSING);
            }
            self.validate()?;
            let verified = pull(&self.parent.join(&self.name), &head.token).map_err(message)?;
            if self.dir.sync_all().is_err() || !self.same_parent() {
                return Err(UNCERTAIN);
            }
            Ok(json!({"name": self.name, "indexes": verified.indexes}))
        }
    }

    fn run(
        gate: &Mutex<()>,
        form: impl FnOnce() -> Result<Option<Access>, &'static str>,
        destination: impl FnOnce() -> Result<Option<Destination>, &'static str>,
    ) -> Result<Value, &'static str> {
        let _guard = gate.try_lock().map_err(|_| BUSY)?;
        let Some(Access { remote, key, .. }) = form()? else {
            return Ok(Value::Null);
        };
        let Some(key) = key else {
            return remote.head().map(summary).map_err(message);
        };
        if key.trim().is_empty() || key.len() > 8192 {
            return Err("请输入有效的仓库密钥或口令");
        }
        let Some(output) = destination()? else {
            return Ok(Value::Null);
        };
        let head = remote.head().map_err(message)?;
        output.fetch(head, |path, expected| {
            remote.pull_checked(path, &key, expected)
        })
    }

    fn modal<T: Send + 'static>(
        window: &WebviewWindow,
        show: impl FnOnce(&gtk::ApplicationWindow) -> Result<Option<T>, &'static str> + Send + 'static,
    ) -> Result<Option<T>, &'static str> {
        let (tx, rx) = mpsc::sync_channel(1);
        let owner = window.clone();
        window
            .run_on_main_thread(move || {
                if let Ok(parent) = owner.gtk_window() {
                    let _ = tx.send(show(&parent));
                }
            })
            .map_err(|_| UNAVAILABLE)?;
        let result = rx.recv().map_err(|_| UNAVAILABLE)??;
        if result.is_some() && !super::local(window) {
            return Err("窗口不可用");
        }
        Ok(result)
    }

    pub(super) fn check(window: &WebviewWindow, download: bool) -> Result<Value, &'static str> {
        run(
            &GATE,
            || {
                modal(window, move |parent| {
                    prompt(
                        parent,
                        if download {
                            Purpose::Download
                        } else {
                            Purpose::Inspect
                        },
                    )
                })
            },
            || {
                let Some(parent) =
                    workspace::choose(window, "选择 WebDAV 加密副本的保存目录", "下载副本", true)
                        .map_err(|_| UNAVAILABLE)?
                else {
                    return Ok(None);
                };
                if !super::local(window) {
                    return Err("窗口不可用");
                }
                Destination::new(window.state::<Workspaces>().root(), parent, Uuid::new_v4())
                    .map(Some)
            },
        )
    }

    fn confirm_plaintext(
        parent: &gtk::ApplicationWindow,
        source: &str,
        destination: &str,
    ) -> Option<Zeroizing<String>> {
        let dialog = Dialog::with_buttons(
            Some("离线恢复为明文副本"),
            Some(parent),
            DialogFlags::MODAL | DialogFlags::DESTROY_WITH_PARENT,
            &[
                ("取消", ResponseType::Cancel),
                ("恢复为明文副本", ResponseType::Accept),
            ],
        );
        dialog.set_default_size(520, -1);
        let content = dialog.content_area();
        content.set_border_width(16);
        content.set_spacing(8);
        label(
            &content,
            "只恢复本地仓库中的最新快照，不联网，不导入或覆盖当前笔记。将在下方目录中新建独立明文副本，文件不再加密。请选择可信的本地位置，避免云盘同步目录。异常中断可能留下明文临时文件。",
        );
        label(&content, &format!("加密仓库：{source}"));
        label(&content, &format!("明文保存位置：{destination}"));
        let key = masked(&content, "仓库密钥或口令", "仅用于本次离线恢复，不保存");
        // A Return in the key field is not consent to publish plaintext.
        key.set_activates_default(false);
        key.connect_activate(|e| e.stop_signal_emission_by_name("activate"));
        dialog.show_all();
        key.grab_focus();
        let result =
            (dialog.run() == ResponseType::Accept).then(|| Zeroizing::new(key.buffer().text()));
        key.set_text("");
        dialog.close();
        result
    }

    // The native confirmation must be able to show both paths faithfully,
    // without markup, control characters or bidi direction overrides.
    fn display_path(path: &Path) -> Result<&str, &'static str> {
        path.to_str()
            .filter(|s| {
                !s.chars().any(|c| {
                    c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
                })
            })
            .ok_or(BAD_FOLDER)
    }

    fn recover(
        gate: &Mutex<()>,
        root: &Path,
        source: impl FnOnce() -> Result<Option<PathBuf>, &'static str>,
        destination: impl FnOnce() -> Result<Option<PathBuf>, &'static str>,
        confirm: impl FnOnce(&str, &str) -> Result<Option<Zeroizing<String>>, &'static str>,
    ) -> Result<Value, &'static str> {
        let _guard = gate.try_lock().map_err(|_| BUSY)?;
        let Some(repo) = source()? else {
            return Ok(Value::Null);
        };
        outside_profile(root, &repo)?;
        if root.starts_with(&repo) {
            return Err(BAD_FOLDER);
        }
        let input = offline::Folder::open(&repo).map_err(|_| BAD_FOLDER)?;
        let Some(parent) = destination()? else {
            return Ok(Value::Null);
        };
        outside_profile(root, &parent)?;
        if parent.starts_with(&repo) {
            return Err(BAD_FOLDER);
        }
        let output = offline::Folder::open(&parent).map_err(|_| BAD_FOLDER)?;
        let Some(key) = confirm(display_path(&repo)?, display_path(&parent)?)? else {
            return Ok(Value::Null);
        };
        if key.trim().is_empty() || key.len() > 8192 {
            return Err(RESTORE_FAILED);
        }
        let result =
            offline::restore_download(&input, &output, &key).map_err(|_| RESTORE_FAILED)?;
        if !result.durable {
            return Err(RESTORE_UNCERTAIN);
        }
        Ok(json!({"name": result.name, "files": result.files, "bytes": result.bytes}))
    }

    pub(super) fn restore(window: &WebviewWindow) -> Result<Value, String> {
        let profiles = window.state::<Workspaces>();
        let pick = |title, accept| {
            let selected =
                workspace::choose(window, title, accept, false).map_err(|_| UNAVAILABLE)?;
            if selected.is_some() && !super::local(window) {
                return Err("窗口不可用");
            }
            Ok(selected)
        };
        // Prevent a workspace switch/normal exit while producing plaintext.
        // Do not lock the kernel or open the active notes database.
        profiles.while_idle(|| {
            recover(
                &GATE,
                profiles.root(),
                || pick("选择要离线恢复的加密仓库", "选择仓库"),
                || pick("选择明文副本的保存目录", "选择目录"),
                |repo, parent| {
                    let repo = repo.to_owned();
                    let parent = parent.to_owned();
                    modal(window, move |owner| {
                        Ok(confirm_plaintext(owner, &repo, &parent))
                    })
                },
            )
            .map_err(String::from)
        })
    }

    // Native-only summary: no secret, username, authentication token, or
    // server-supplied message goes into the confirmation or its IPC response.
    struct Preview {
        path: String,
        target: String,
        prefix: String,
        snapshot: String,
        files: usize,
        bytes: u64,
    }

    fn confirm_first(parent: &gtk::ApplicationWindow, preview: Preview) -> bool {
        let dialog = Dialog::with_buttons(
            Some("确认首次发布 WebDAV 加密快照"),
            Some(parent),
            DialogFlags::MODAL | DialogFlags::DESTROY_WITH_PARENT,
            &[
                ("取消", ResponseType::Cancel),
                ("首次发布", ResponseType::Accept),
            ],
        );
        dialog.set_default_size(600, -1);
        let content = dialog.content_area();
        content.set_border_width(16);
        content.set_spacing(8);
        label(
            &content,
            "未读到主引用、索引目录或同步锁。这不证明目录为空或身份验证已通过。请核对以下目标，只在可信的专用目录首次发布。",
        );
        let scroll = gtk::ScrolledWindow::new(None::<&gtk::Adjustment>, None::<&gtk::Adjustment>);
        scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        scroll.set_min_content_height(200);
        scroll.set_can_focus(false);
        let fields = gtk::Box::new(gtk::Orientation::Vertical, 6);
        label(&fields, &format!("目标：{}", preview.target));
        label(
            &fields,
            &format!("相对前缀：{}/siyuan/repo", preview.prefix),
        );
        label(&fields, &format!("本地加密仓库：{}", preview.path));
        label(&fields, &format!("最新快照：{}", preview.snapshot));
        label(
            &fields,
            &format!(
                "{} 个文件，解密后共 {} 字节。上限：10 万个对象、64 GiB。",
                preview.files, preview.bytes
            ),
        );
        scroll.add(&fields);
        content.pack_start(&scroll, true, true, 0);
        label(
            &content,
            "只发布最新快照，不上传全部历史。索引备注、设备信息等元数据可能为明文。将尝试创建目录、测试条件写入、获取同步锁并上传加密对象。中断可能留下目录、临时文件或未引用对象。不会导入笔记、覆盖已有主引用或开启自动同步。",
        );
        dialog.set_default_response(ResponseType::Cancel);
        dialog.show_all();
        if let Some(cancel) = dialog.widget_for_response(ResponseType::Cancel) {
            cancel.grab_focus();
        }
        let accepted = dialog.run() == ResponseType::Accept;
        dialog.close();
        accepted
    }

    fn publish_once(
        gate: &Mutex<()>,
        root: &Path,
        source: impl FnOnce() -> Result<Option<PathBuf>, &'static str>,
        form: impl FnOnce() -> Result<Option<Access>, &'static str>,
        confirm: impl FnOnce(Preview) -> Result<bool, &'static str>,
    ) -> Result<Value, &'static str> {
        let _guard = gate.try_lock().map_err(|_| BUSY)?;
        let Some(path) = source()? else {
            return Ok(Value::Null);
        };
        outside_profile(root, &path)?;
        if root.starts_with(&path) {
            return Err(BAD_FOLDER);
        }
        let folder = offline::Folder::open(&path).map_err(|_| BAD_FOLDER)?;
        let path = display_path(&path)?.to_owned();
        let Some(access) = form()? else {
            return Ok(Value::Null);
        };
        let key = access.key.ok_or(REVIEW_FAILED)?;
        let relative = access.prefix.ok_or(REVIEW_FAILED)?;
        let prefix = display_path(Path::new(relative.as_str()))?.to_owned();
        let review =
            FirstUpload::review(access.remote, folder, key).map_err(|error| match error {
                Error::Invalid(FIRST_OCCUPIED) => FIRST_OCCUPIED,
                _ => REVIEW_FAILED,
            })?;
        let (snapshot, files, bytes) = review.snapshot();
        if !confirm(Preview {
            path,
            target: review.target().to_owned(),
            prefix,
            snapshot: snapshot.to_owned(),
            files,
            bytes,
        })? {
            return Ok(Value::Null);
        }
        // Only this branch can write. Do not automatically retry or report
        // failure as a rollback once conditions, locks or objects are touched.
        let result = review.publish().map_err(|_| PUBLISH_UNCERTAIN)?;
        Ok(json!({
            "files":result.files, "bytes":result.bytes,
            "catalog_current":result.catalog_current, "lease_released":result.lease_released,
        }))
    }

    pub(super) fn publish(window: &WebviewWindow) -> Result<Value, &'static str> {
        publish_once(
            &GATE,
            window.state::<Workspaces>().root(),
            || {
                let picked =
                    workspace::choose(window, "选择要首次发布的加密仓库", "选择仓库", false)
                        .map_err(|_| UNAVAILABLE)?;
                if picked.is_some() && !super::local(window) {
                    return Err("窗口不可用");
                }
                Ok(picked)
            },
            || modal(window, |parent| prompt(parent, Purpose::FirstUpload)),
            |preview| {
                if !super::local(window) {
                    return Err("窗口不可用");
                }
                modal(window, move |parent| {
                    Ok(Some(confirm_first(parent, preview)))
                })
                .map(|accepted| accepted == Some(true))
            },
        )
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn cancellation_and_overlapping_prompts_never_reach_transport() {
            let gate = Mutex::new(());
            let result = run(
                &gate,
                || {
                    assert_eq!(
                        run(
                            &gate,
                            || panic!("second prompt"),
                            || panic!("unexpected folder picker")
                        ),
                        Err(BUSY)
                    );
                    Ok(None)
                },
                || panic!("unexpected folder picker"),
            );
            assert_eq!(result, Ok(Value::Null));
            assert_eq!(
                run(&gate, || Ok(None), || panic!("unexpected folder picker")),
                Ok(Value::Null)
            );
        }

        #[test]
        fn no_ref_is_not_proof_of_access_and_results_hide_version_material() {
            let head = |latest, indexes, catalog_current| Head {
                latest,
                indexes,
                catalog_current,
                sequence_current: None,
                token: "not-for-the-renderer".into(),
            };
            assert_eq!(
                summary(head(None, 0, true)),
                json!({
                    "has_latest": false, "indexes": 0, "catalog_current": false
                })
            );
            for current in [true, false] {
                assert_eq!(
                    summary(head(Some("a".repeat(40)), 3, current)),
                    json!({
                        "has_latest": true, "indexes": 3, "catalog_current": current
                    })
                );
            }
        }

        #[test]
        fn invalid_input_fails_locally_and_dynamic_error_details_are_redacted() {
            let gate = Mutex::new(());
            let error = run(
                &gate,
                || {
                    Remote::new(
                        "http://127.0.0.1:1",
                        "../bad",
                        "sample-user",
                        "sample-password",
                    )
                    .map(|remote| {
                        Some(Access {
                            remote,
                            key: None,
                            prefix: None,
                        })
                    })
                    .map_err(message)
                },
                || panic!("unexpected folder picker"),
            )
            .unwrap_err();
            for value in ["127.0.0.1", "bad", "sample-user", "sample-password"] {
                assert!(!error.contains(value));
            }
            assert!(!message(Error::File("private detail".into())).contains("private detail"));
        }

        fn access(endpoint: &str, key: &str) -> Access {
            Access {
                remote: Remote::new(endpoint, "synthetic", "test-user", "test-password").unwrap(),
                key: Some(Zeroizing::new(key.to_owned())),
                prefix: None,
            }
        }

        #[test]
        fn download_picker_cancellation_missing_key_and_unsafe_targets_never_connect() {
            use std::{net::TcpListener, os::unix::fs::symlink};
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            listener.set_nonblocking(true).unwrap();
            let endpoint = format!("http://{}", listener.local_addr().unwrap());
            let gate = Mutex::new(());
            let form = || Ok(Some(access(&endpoint, "synthetic-key")));
            assert_eq!(run(&gate, form, || Ok(None)), Ok(Value::Null));
            for key in ["   ", &"x".repeat(8193)] {
                assert!(
                    run(
                        &gate,
                        || Ok(Some(access(&endpoint, key))),
                        || panic!("unexpected folder picker")
                    )
                    .is_err()
                );
            }
            let base = tempfile::tempdir().unwrap();
            let root = base.path().join("profile");
            let managed = root.join(".renderer-profiles/child");
            let out = base.path().join("out");
            let alias = base.path().join("alias");
            fs::create_dir_all(&managed).unwrap();
            fs::create_dir(&out).unwrap();
            symlink(&out, &alias).unwrap();
            let id = Uuid::new_v4();
            let existing = out.join(format!("obobsang-webdav-{}", id.simple()));
            fs::create_dir(&existing).unwrap();
            fs::write(existing.join("keep"), b"original").unwrap();
            for parent in [
                root.clone(),
                managed,
                alias,
                out.join("../out"),
                out.clone(),
                base.path().join("missing"),
                PathBuf::from("."),
            ] {
                assert!(
                    run(&gate, form, || Destination::new(&root, parent, id)
                        .map(Some))
                    .is_err()
                );
            }
            assert_eq!(fs::read(existing.join("keep")).unwrap(), b"original");
            assert_eq!(listener.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
        }

        #[test]
        fn rechecks_identity_and_collisions_after_inspecting_the_remote_head() {
            let base = tempfile::tempdir().unwrap();
            let root = base.path().join("profile");
            let out = base.path().join("out");
            fs::create_dir(&out).unwrap();
            let head = || Head {
                latest: Some("a".repeat(40)),
                token: "synthetic".into(),
                indexes: 1,
                catalog_current: true,
                sequence_current: None,
            };
            let pick = || Destination::new(&root, out.clone(), Uuid::new_v4()).unwrap();
            let moved = pick();
            fs::rename(&out, base.path().join("moved")).unwrap();
            fs::create_dir(&out).unwrap();
            assert_eq!(
                moved.fetch(head(), |_, _| panic!("changed parent")),
                Err(BAD_FOLDER)
            );
            let collision = pick();
            let existing = out.join(&collision.name);
            fs::create_dir(&existing).unwrap();
            assert!(collision.fetch(head(), |_, _| panic!("collision")).is_err());
            assert_eq!(fs::read_dir(existing).unwrap().count(), 0);
            assert_eq!(
                pick().fetch(
                    Head {
                        latest: None,
                        ..head()
                    },
                    |_, _| panic!("missing tip")
                ),
                Err(MISSING)
            );
        }

        #[test]
        fn offline_cancellation_profile_and_overlap_checks_precede_any_restore() {
            use std::os::unix::fs::symlink;
            let gate = Mutex::new(());
            let base = tempfile::tempdir().unwrap();
            let root = base.path().join("profile");
            let repo = base.path().join("repo");
            let target = base.path().join("output");
            let alias = base.path().join("alias");
            let nested = repo.join("objects");
            let managed = base.path().join(".renderer-profiles/other");
            for path in [&root, &target, &nested, &managed] {
                fs::create_dir_all(path).unwrap();
            }
            symlink(&target, &alias).unwrap();
            let source = || Ok(Some(repo.clone()));
            let output = || Ok(Some(target.clone()));
            let never = |_: &str, _: &str| panic!("unexpected key prompt");
            assert_eq!(
                recover(&gate, &root, || Ok(None), || panic!(), never),
                Ok(Value::Null)
            );
            assert_eq!(
                recover(&gate, &root, source, || Ok(None), never),
                Ok(Value::Null)
            );
            assert_eq!(
                recover(&gate, &root, source, output, |a, b| {
                    assert_eq!(Path::new(a), repo);
                    assert_eq!(Path::new(b), target);
                    assert_eq!(run(&gate, || panic!(), || panic!()), Err(BUSY));
                    Ok(None)
                }),
                Ok(Value::Null)
            );
            for bad in [&repo, &nested, &managed, &root, &alias] {
                assert_eq!(
                    recover(&gate, &root, source, || Ok(Some(bad.clone())), never),
                    Err(BAD_FOLDER)
                );
            }
            for bad in [&root, &managed, &alias] {
                assert_eq!(
                    recover(&gate, &root, || Ok(Some(bad.clone())), || panic!(), never),
                    Err(BAD_FOLDER)
                );
            }
            for key in ["", &"x".repeat(8193)] {
                assert_eq!(
                    recover(&gate, &root, source, output, |_, _| Ok(Some(
                        Zeroizing::new(key.to_owned())
                    ))),
                    Err(RESTORE_FAILED)
                );
            }
            assert_eq!(fs::read_dir(target).unwrap().count(), 0);
            assert_eq!(fs::read_dir(root).unwrap().count(), 0);
        }

        #[test]
        fn downloads_only_the_verified_encrypted_tip_and_fails_closed_on_change_or_wrong_key() {
            use base64::{Engine, engine::general_purpose::STANDARD};
            use obobsang::repository;
            use std::{
                io::{BufRead, BufReader, Write},
                net::TcpListener,
                os::unix::fs::PermissionsExt,
                thread,
                time::Duration,
            };
            let base = tempfile::tempdir().unwrap();
            let data = base.path().join("source");
            let repo = base.path().join("encrypted");
            fs::create_dir(&data).unwrap();
            fs::write(data.join("note.txt"), "一次性测试内容").unwrap();
            let random_key = || STANDARD.encode(Uuid::new_v4().into_bytes().repeat(2));
            let key = random_key();
            let snapshot = repository::create(&data, &repo, &key).unwrap();
            let catalogue = json!({"indexes":[{"id":snapshot.id}]}).to_string();
            let catalogue = zstd::encode_all(catalogue.as_bytes(), 1).unwrap();

            for case in ["success", "new-etag", "wrong-key"] {
                let listener = TcpListener::bind("127.0.0.1:0").unwrap();
                listener.set_nonblocking(true).unwrap();
                let endpoint = format!("http://{}", listener.local_addr().unwrap());
                let out = base.path().join(case);
                fs::create_dir(&out).unwrap();
                let id = Uuid::new_v4();
                let dest = Destination::new(&base.path().join("profile"), out.clone(), id).unwrap();
                let secret = if case == "wrong-key" {
                    random_key()
                } else {
                    key.clone()
                };
                let input = access(&endpoint, &secret);
                let client = thread::spawn(move || {
                    run(&Mutex::new(()), || Ok(Some(input)), || Ok(Some(dest)))
                });

                let mut reads = 0;
                let mut requested_index = false;
                while !client.is_finished() {
                    let mut socket = match listener.accept() {
                        Ok((socket, _)) => socket,
                        Err(e) if e.kind() == ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(1));
                            continue;
                        }
                        Err(_) => panic!("synthetic server unavailable"),
                    };
                    socket
                        .set_read_timeout(Some(Duration::from_secs(3)))
                        .unwrap();
                    let mut lines = BufReader::new(&socket).lines();
                    let request = lines.next().unwrap().unwrap();
                    let path = request
                        .strip_prefix("GET /synthetic/siyuan/repo/")
                        .unwrap()
                        .split_once(' ')
                        .unwrap()
                        .0;
                    for line in lines {
                        let line = line.unwrap();
                        if line.is_empty() {
                            break;
                        }
                        assert!(!line.contains(&secret));
                    }
                    let (status, payload) = match path {
                        "refs/latest" => {
                            reads += 1;
                            ("200 OK", snapshot.id.as_bytes().to_vec())
                        }
                        "indexes-v2.json" => ("200 OK", catalogue.clone()),
                        "lock-sync" => ("404 Not Found", Vec::new()),
                        _ if (path.starts_with("indexes/") || path.starts_with("objects/"))
                            && path.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'/') =>
                        {
                            requested_index |= path.starts_with("indexes/");
                            ("200 OK", fs::read(repo.join(path)).unwrap())
                        }
                        _ => panic!("unexpected repository request"),
                    };
                    let version = if case == "new-etag" && reads > 1 {
                        2
                    } else {
                        1
                    };
                    write!(socket,"HTTP/1.1 {status}\r\nContent-Length: {}\r\nETag: \"{version}\"\r\nConnection: close\r\n\r\n",payload.len()).unwrap();
                    socket.write_all(&payload).unwrap();
                }
                let result = client.join().unwrap();
                assert!(reads >= 2, "{case}");
                if case != "success" {
                    assert!(result.is_err(), "{case}");
                    assert_eq!(requested_index, case == "wrong-key");
                    assert_eq!(fs::read_dir(&out).unwrap().count(), 0);
                    continue;
                }
                let name = format!("obobsang-webdav-{}", id.simple());
                assert_eq!(result.unwrap(), json!({"name":name,"indexes":1}));
                assert_eq!(fs::read_dir(&out).unwrap().count(), 1);
                let copy = out.join(name);
                assert_eq!(copy.metadata().unwrap().permissions().mode() & 0o077, 0);
                assert!(!copy.join("note.txt").exists());
                // No listener exists during the offline command. The host
                // returns only a generated basename and bounded counts.
                drop(listener);
                let restored = base.path().join("verification-only");
                repository::restore(&copy, &restored, &key).unwrap();
                assert_eq!(
                    fs::read(restored.join("note.txt")).unwrap(),
                    fs::read(data.join("note.txt")).unwrap()
                );
                let output = base.path().join("offline-output");
                fs::create_dir(&output).unwrap();
                let restore = |secret: String| {
                    recover(
                        &Mutex::new(()),
                        &base.path().join("profile"),
                        || Ok(Some(copy.clone())),
                        || Ok(Some(output.clone())),
                        |_, _| Ok(Some(Zeroizing::new(secret))),
                    )
                };
                assert_eq!(restore(random_key()), Err(RESTORE_FAILED));
                assert_eq!(fs::read_dir(&output).unwrap().count(), 0);
                let result = restore(key.clone()).unwrap();
                let name = result["name"].as_str().unwrap();
                let suffix = name.strip_prefix("obobsang-restored-").unwrap();
                assert_eq!(suffix.len(), 32);
                assert_eq!(
                    Uuid::parse_str(suffix).unwrap().simple().to_string(),
                    suffix
                );
                let expected = fs::read(data.join("note.txt")).unwrap();
                assert_eq!(
                    result,
                    json!({"name":name,"files":1,"bytes":expected.len()})
                );
                assert_eq!(
                    fs::read(output.join(name).join("note.txt")).unwrap(),
                    expected
                );
                assert_eq!(fs::read_dir(&output).unwrap().count(), 1);
                assert!(!copy.join("note.txt").exists());
            }
        }
    }
}
