//! Only controls the invoking local renderer. A close request must go through
//! the same CloseRequested handler as the window manager's close shortcut.
use tauri::WebviewWindow;

pub(super) fn local(url: &tauri::Url) -> bool {
    matches!(
        (url.scheme(), url.host_str()),
        ("tauri", Some("localhost")) | ("http" | "https", Some("tauri.localhost"))
    ) && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
        && url.path() == "/stage/build/desktop/index.html"
}

#[tauri::command]
pub(super) fn renderer_window(
    window: WebviewWindow,
    action: &str,
) -> Result<Option<(bool, bool)>, String> {
    let url = window.url().map_err(|e| e.to_string())?;
    if window.label() != "renderer" || !local(&url) {
        return Err("窗口不可用".into());
    }
    match action {
        "state" => {
            let maximized = window.is_maximized().map_err(|e| e.to_string())?;
            let fullscreen = window.is_fullscreen().map_err(|e| e.to_string())?;
            return Ok(Some((maximized, fullscreen)));
        }
        "drag" => window.start_dragging(),
        "minimize" => window.minimize(),
        "close" => window.close(),
        "maximize" => window.maximize(),
        "restore" | "toggle" if window.is_fullscreen().map_err(|e| e.to_string())? => {
            window.set_fullscreen(false)
        }
        "restore" => window.unmaximize(),
        "toggle" if window.is_maximized().map_err(|e| e.to_string())? => window.unmaximize(),
        "toggle" => window.maximize(),
        _ => return Err("不支持的窗口操作".into()),
    }
    .map_err(|e| e.to_string())?;
    Ok(None)
}

#[test]
fn renderer_never_navigates_to_external_content() {
    let allowed = |url: &str| local(&tauri::Url::parse(url).unwrap());
    for prefix in [
        "tauri://localhost",
        "http://tauri.localhost",
        "https://tauri.localhost",
    ] {
        assert!(allowed(&format!(
            "{prefix}/stage/build/desktop/index.html#home"
        )));
    }
    for url in [
        "https://example.org/stage/build/desktop/index.html",
        "tauri://localhost/assets/some.html",
        "http://tauri.localhost:8080/stage/build/desktop/index.html",
        "http://outside@tauri.localhost/stage/build/desktop/index.html",
        "about:blank",
    ] {
        assert!(!allowed(url));
    }
}
