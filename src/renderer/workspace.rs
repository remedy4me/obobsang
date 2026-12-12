//! Native-only workspace management for the SiYuan main window.
#[path = "workspace_store.rs"]
mod store;
use serde_json::Value;
use std::path::PathBuf;
pub(super) use store::Request;
pub use store::Workspaces;
use tauri::{Manager, WebviewWindow};

#[cfg(target_os = "linux")]
fn choose(window: &WebviewWindow) -> Result<Option<PathBuf>, String> {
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
                Some("选择思源工作空间或笔记本目录 · 只读导入为独立副本"),
                Some(&parent),
                gtk::FileChooserAction::SelectFolder,
                Some("导入副本"),
                Some("取消"),
            );
            picker.set_modal(true);
            picker.set_create_folders(false);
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
fn choose(_: &WebviewWindow) -> Result<Option<PathBuf>, String> {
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
            Request::Import { name } => profiles.create(&name, true, || choose(&window)),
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
