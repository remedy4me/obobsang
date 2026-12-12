//! Linux desktop startup. The secondary exits before initializing GTK or WebKit.
use obobsang::{
    instance::{self, Claim, ListenerGuard},
    launch::{Inbox, Launch},
};
use std::{
    cell::OnceCell,
    ffi::OsString,
    sync::mpsc::{self, Sender},
    time::Duration,
};
use tauri::{AppHandle, Manager, WebviewWindowBuilder};

pub struct Primary {
    pub ready: Sender<AppHandle>,
    pub directory: std::path::PathBuf,
    pub listener: ListenerGuard,
}

pub fn claim(identifier: &str, args: &[OsString]) -> Result<Option<Primary>, String> {
    // Same default as PathResolver::app_local_data_dir. Check it at setup
    // so a future appDirectoriesOverride cannot silently split the profile.
    let base = dirs::data_local_dir().ok_or("无法找到本地数据目录")?;
    let directory = super::profile_path(base.join(identifier));
    std::fs::create_dir_all(&directory).map_err(|e| e.to_string())?;
    let (ready, receiver) = mpsc::channel();
    let owner = OnceCell::new();
    let claim = instance::claim(&directory, args, move |args| {
        // A second process may arrive between bind and Store::open. Accept
        // only once setup has successfully opened this profile's database.
        let app = match owner.get() {
            Some(app) => app,
            None => {
                let app = receiver
                    .recv_timeout(Duration::from_secs(3))
                    .map_err(|_| "主窗口尚未就绪，请稍后重试")?;
                owner.get_or_init(|| app)
            }
        };
        activate(app, args)
    })?;
    match claim {
        Claim::Forwarded => Ok(None),
        Claim::Primary(listener) => Ok(Some(Primary {
            ready,
            directory,
            listener,
        })),
    }
}

fn activate(app: &AppHandle, args: Vec<OsString>) -> Result<(), String> {
    let request = Launch::from_args(args).map_err(|e| e.to_string())?;
    let window = if let Some(window) = app.get_webview_window("main") {
        window
    } else {
        // A detached note may outlive the main window. Never navigate that
        // note away from a draft to service an external request.
        if app.webview_windows().is_empty() {
            return Err("应用正在退出，请重新启动".into());
        }
        let config = app
            .config()
            .app
            .windows
            .iter()
            .find(|w| w.label == "main")
            .ok_or("缺少主窗口配置")?;
        WebviewWindowBuilder::from_config(app, config)
            .and_then(|builder| builder.build())
            .map_err(|e| e.to_string())?
    };
    let queued = app.state::<Inbox>().push(request)?;
    let _ = window.show();
    let _ = window.unminimize();
    let _ = window.set_focus();
    if queued {
        // Payloads stay native. A newly created page also drains on load.
        window
            .eval("window.dispatchEvent(new Event('obobsang-launch'))")
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}
