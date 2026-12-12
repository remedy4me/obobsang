//! The native close event is synchronous. Defer destruction until the exact
//! close request is acknowledged after all upstream editors have flushed.
use super::workspace::Workspaces;
use std::{
    sync::Mutex,
    time::{Duration, Instant},
};
use tauri::{Manager, WebviewWindow, WindowEvent};

#[derive(Default)]
struct Guard {
    armed: bool,
    serial: u32,
    pending: Option<(u32, Instant)>,
}
impl Guard {
    fn start(&mut self, now: Instant) -> Option<u32> {
        if self
            .pending
            .is_some_and(|(_, t)| now.saturating_duration_since(t) < Duration::from_secs(45))
        {
            return None;
        }
        self.serial = self.serial.wrapping_add(1).max(1);
        self.pending = Some((self.serial, now));
        Some(self.serial)
    }
    fn finish(&mut self, id: u32) -> bool {
        if !self.pending.is_some_and(|(current, _)| current == id) {
            return false;
        }
        self.pending = None;
        true
    }
}
pub(super) fn install(window: &WebviewWindow) {
    let app = window.app_handle().clone();
    app.manage(Mutex::new(Guard::default()));
    window.on_window_event(move |event| {
        let WindowEvent::CloseRequested { api, .. } = event else {
            return;
        };
        let state = app.state::<Mutex<Guard>>();
        let Ok(mut guard) = state.lock() else {
            api.prevent_close();
            return;
        };
        // Loading failures before the workspace is interactive must not trap
        // the user inside a blank window.
        if !guard.armed {
            return;
        }
        api.prevent_close();
        let Some(serial) = guard.start(Instant::now()) else {
            return;
        };
        drop(guard);
        if let Some(window) = app.get_webview_window("renderer")
            && window
                .eval(format!("window.obobsangClose({serial})"))
                .is_err()
        {
            if let Ok(mut state) = state.lock() {
                state.finish(serial);
            }
            let _ = app.state::<Workspaces>().finish(false);
        }
    });
}

#[tauri::command]
pub(super) fn renderer_close(window: WebviewWindow, action: &str, id: u32) -> Result<(), String> {
    const ERROR: &str = "窗口关闭请求无效";
    if window.label() != "renderer" || !window.url().is_ok_and(|url| super::window::local(&url)) {
        return Err(ERROR.into());
    }
    let state = window.state::<Mutex<Guard>>();
    let mut guard = state.lock().map_err(|_| ERROR)?;
    if action == "ready" && id == 0 {
        guard.armed = true;
        return Ok(());
    }
    if !matches!(action, "cancel" | "saved") || !guard.finish(id) {
        return Err(ERROR.into());
    }
    drop(guard);
    let profiles = window.state::<Workspaces>();
    let restart = profiles.finish(action == "saved")?;
    if action == "saved" {
        if restart {
            window.app_handle().request_restart();
        } else {
            window.destroy().map_err(|_| "无法关闭当前窗口")?;
        }
    }
    Ok(())
}

#[test]
fn close_acknowledgements_require_a_live_request() {
    let mut g = Guard::default();
    let now = Instant::now();
    assert!(!g.finish(0));
    let first = g.start(now).unwrap();
    assert!(g.start(now).is_none());
    let second = g.start(now + Duration::from_secs(50)).unwrap();
    assert!(!g.finish(first));
    assert!(g.finish(second));
    assert!(!g.finish(second));
}
