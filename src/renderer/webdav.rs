//! One user-initiated, read-only check of a self-hosted DejaVu repository.
//! No endpoint, credentials, paths or repository key are accepted from JS.
use serde_json::Value;
use tauri::WebviewWindow;

fn local(window: &WebviewWindow) -> bool {
    window.label() == "renderer" && window.url().is_ok_and(|url| super::window::local(&url))
}

#[tauri::command]
pub(super) async fn renderer_webdav_head(window: WebviewWindow) -> Result<Value, String> {
    if !local(&window) {
        return Err("窗口不可用".into());
    }
    #[cfg(target_os = "linux")]
    {
        tauri::async_runtime::spawn_blocking(move || linux::check(&window))
            .await
            .map_err(|_| "WebDAV 检查失败")?
            .map_err(String::from)
    }
    #[cfg(not(target_os = "linux"))]
    Err("本平台暂不支持原生 WebDAV 检查".into())
}

#[cfg(target_os = "linux")]
mod linux {
    use super::{Value, WebviewWindow};
    use gtk::{Dialog, DialogFlags, Entry, Label, ResponseType, prelude::*};
    use obobsang::{
        Error,
        repository::webdav::{Head, Remote},
    };
    use serde_json::json;
    use std::sync::{Mutex, mpsc};
    use zeroize::Zeroizing;

    const UNAVAILABLE: &str = "无法打开 WebDAV 检查窗口";
    const BUSY: &str = "已有 WebDAV 检查在进行，请稍后重试";

    // Never forward a URI, server response, transport error or credentials.
    fn message(error: Error) -> &'static str {
        match error {
            Error::Invalid(reason) => reason,
            _ => "无法读取 WebDAV 快照，请检查服务地址、目录和权限",
        }
    }

    fn prompt(parent: &gtk::ApplicationWindow) -> Result<Option<Remote>, &'static str> {
        let dialog = Dialog::with_buttons(
            Some("只读检查 WebDAV 快照"),
            Some(parent),
            DialogFlags::MODAL | DialogFlags::DESTROY_WITH_PARENT,
            &[
                ("取消", ResponseType::Cancel),
                ("只读检查", ResponseType::Accept),
            ],
        );
        dialog.set_default_size(520, -1);
        let content = dialog.content_area();
        content.set_border_width(16);
        content.set_spacing(8);
        let label = |text: &str| {
            let caption = Label::new(Some(text));
            caption.set_xalign(0.);
            caption.set_line_wrap(true);
            caption.set_max_width_chars(56);
            content.pack_start(&caption, false, false, 0);
        };
        label(
            "只向下方服务器发送 WebDAV 账号和密码，请确认地址可信。仅读取相对目录下 siyuan/repo 的最新快照引用和历史索引，不写入、不传输笔记正文，也不需要仓库密钥。",
        );
        let field = |title: &str, hint: &str, limit| {
            label(title);
            let entry = Entry::new();
            entry.set_placeholder_text(Some(hint));
            // Leave one extra character so an overlong value fails validation
            // instead of silently using a truncated URL or credential.
            entry.set_max_length(limit + 1);
            entry.set_input_hints(gtk::InputHints::NO_SPELLCHECK | gtk::InputHints::NO_EMOJI);
            content.pack_start(&entry, false, false, 0);
            entry
        };
        let endpoint = field("WebDAV 服务地址", "https://dav.example.invalid/files", 2048);
        let directory = field("相对目录", "例如：同步/笔记", 1024);
        let username = field("用户名", "WebDAV 用户名", 1024);
        let password = field("密码", "WebDAV 专用密码，不是仓库密钥", 8192);
        password.set_visibility(false);
        password.set_input_purpose(gtk::InputPurpose::Password);
        password.set_im_module(Some("gtk-im-context-simple"));
        password.drag_source_unset();
        password.connect_copy_clipboard(|e| e.stop_signal_emission_by_name("copy-clipboard"));
        password.connect_cut_clipboard(|e| e.stop_signal_emission_by_name("cut-clipboard"));
        password.set_activates_default(true);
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
            .map(Some)
            .map_err(message)
        } else {
            Ok(None)
        };
        for entry in [endpoint, directory, username, password] {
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

    fn run(
        gate: &Mutex<()>,
        choose: impl FnOnce() -> Result<Option<Remote>, &'static str>,
    ) -> Result<Value, &'static str> {
        let _guard = gate.try_lock().map_err(|_| BUSY)?;
        let Some(remote) = choose()? else {
            return Ok(Value::Null);
        };
        remote.head().map(summary).map_err(message)
    }

    pub(super) fn check(window: &WebviewWindow) -> Result<Value, &'static str> {
        // This guard covers both the modal and the read, never the kernel.
        static GATE: Mutex<()> = Mutex::new(());
        run(&GATE, || {
            let (tx, rx) = mpsc::sync_channel(1);
            let owner = window.clone();
            window
                .run_on_main_thread(move || {
                    if let Ok(parent) = owner.gtk_window() {
                        let _ = tx.send(prompt(&parent));
                    }
                })
                .map_err(|_| UNAVAILABLE)?;
            let remote = rx.recv().map_err(|_| UNAVAILABLE)??;
            if remote.is_some() && !super::local(window) {
                return Err("窗口不可用");
            }
            Ok(remote)
        })
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn cancellation_and_overlapping_prompts_never_reach_transport() {
            let gate = Mutex::new(());
            let result = run(&gate, || {
                assert_eq!(run(&gate, || panic!("second prompt")), Err(BUSY));
                Ok(None)
            });
            assert_eq!(result, Ok(Value::Null));
            assert_eq!(run(&gate, || Ok(None)), Ok(Value::Null));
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
            let error = run(&gate, || {
                Remote::new(
                    "http://127.0.0.1:1",
                    "../bad",
                    "sample-user",
                    "sample-password",
                )
                .map(Some)
                .map_err(message)
            })
            .unwrap_err();
            for value in ["127.0.0.1", "bad", "sample-user", "sample-password"] {
                assert!(!error.contains(value));
            }
            assert!(!message(Error::File("private detail".into())).contains("private detail"));
        }
    }
}
