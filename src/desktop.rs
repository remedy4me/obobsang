//! Linux desktop startup. The secondary exits before initializing GTK or WebKit.
use obobsang::{
    instance::{self, Claim, ListenerGuard},
    launch::{Inbox, Launch},
    spaces::Space,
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
    pub listener: ListenerGuard,
}

pub fn claim(directory: &std::path::Path, args: &[OsString]) -> Result<Option<Primary>, String> {
    let (ready, receiver) = mpsc::channel();
    let owner = OnceCell::new();
    let claim = instance::claim(directory, args, move |args| {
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
        Claim::Primary(listener) => Ok(Some(Primary { ready, listener })),
    }
}

fn activate(app: &AppHandle, args: Vec<OsString>) -> Result<(), String> {
    let automatic = args.len() == 1 && args[0] == "--open";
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
    } else if automatic {
        if let Some(notice) = app.state::<Space>().forwarded_notice() {
            let _ = window.eval(format!(
                "window.dispatchEvent(new CustomEvent('obobsang-reopen-warning',{{detail:{}}}))",
                serde_json::json!(notice)
            ));
        }
    } else {
        // An explicit switch to an already running process has no launch item.
        let _ = window.eval("window.dispatchEvent(new Event('obobsang-space-activated'))");
    }
    Ok(())
}
