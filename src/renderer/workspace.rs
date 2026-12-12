//! Native-only workspace management for the SiYuan main window.
#[cfg(target_os = "linux")]
#[path = "workspace_backup.rs"]
mod backup;
#[cfg(target_os = "linux")]
#[path = "workspace_export.rs"]
mod export;
#[path = "workspace_store.rs"]
mod store;
use serde_json::Value;
use std::path::PathBuf;
pub(super) use store::Request;
pub use store::Workspaces;
use tauri::{Manager, WebviewWindow};

#[cfg(target_os = "linux")]
pub(super) fn choose(
    window: &WebviewWindow,
    title: &'static str,
    accept: &'static str,
    create_folders: bool,
) -> Result<Option<PathBuf>, String> {
    use gtk::prelude::*;
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let owner = window.clone();
    let unavailable = "无法打开本地目录选择器";
    window
        .run_on_main_thread(move || {
            let Ok(parent) = owner.gtk_window() else {
                return;
            };
            let picker = gtk::FileChooserNative::new(
                Some(title),
                Some(&parent),
                gtk::FileChooserAction::SelectFolder,
                Some(accept),
                Some("取消"),
            );
            picker.set_modal(true);
            picker.set_create_folders(create_folders);
            picker.set_local_only(true);
            picker.set_select_multiple(false);
            let selected = if picker.run() == gtk::ResponseType::Accept {
                picker.filename()
            } else {
                None
            };
            picker.destroy();
            let _ = tx.send(selected);
        })
        .map_err(|_| unavailable)?;
    rx.recv().map_err(|_| unavailable.into())
}

#[cfg(not(target_os = "linux"))]
fn choose(
    _: &WebviewWindow,
    _: &'static str,
    _: &'static str,
    _: bool,
) -> Result<Option<PathBuf>, String> {
    Err("本平台尚未提供原生目录选择器".into())
}

#[tauri::command]
pub(super) async fn renderer_workspace(
    window: WebviewWindow,
    request: Request,
) -> Result<Value, String> {
    let url = window.url().map_err(|_| "窗口不可用")?;
    if window.label() != "renderer" || !super::window::local(&url) {
        return Err("窗口不可用".into());
    }
    tauri::async_runtime::spawn_blocking(move || {
        let profiles = window.state::<Workspaces>();
        match request {
            Request::List {} => profiles.list(),
            Request::Create { name } => profiles.create(&name, false, || Ok(None)),
            Request::Import { name } => profiles.create(&name, true, || {
                choose(
                    &window,
                    "选择思源工作空间或笔记本目录 · 只读导入为独立副本",
                    "导入副本",
                    false,
                )
            }),
            action @ (Request::Backup {} | Request::Export {}) => {
                #[cfg(target_os = "linux")]
                {
                    let exporting = matches!(action, Request::Export {});
                    profiles.while_idle(|| {
                        let (title, accept) = if exporting {
                            ("选择思源数据导出的保存目录", "导出数据")
                        } else {
                            ("选择笔记库备份的保存目录", "保存备份")
                        };
                        let Some(parent) = choose(&window, title, accept, exporting)? else {
                            return Ok(Value::Null);
                        };
                        let state = window.state::<std::sync::Mutex<super::Kernel>>();
                        let kernel = state.lock().map_err(|_| "工作空间不可用")?;
                        let name = if exporting {
                            export::save(&kernel.notes, profiles.dir(), &parent)?
                        } else {
                            backup::save(&kernel.notes, profiles.dir(), &parent)?
                        };
                        Ok(serde_json::json!({"name": name}))
                    })
                }
                #[cfg(not(target_os = "linux"))]
                {
                    let _ = action;
                    Err("本平台尚未提供备份和导出选择器".into())
                }
            }
            Request::Switch { id } => {
                profiles.select(&id)?;
                if window.close().is_err() {
                    profiles.finish(false)?;
                    return Err("无法请求关闭当前窗口".into());
                }
                Ok(Value::Null)
            }
        }
    })
    .await
    .map_err(|_| "工作空间操作失败".to_owned())?
}
