//! WebKitGTK may deliver an empty DataTransfer for a system PNG. Permit a
//! single image request on a native paste chord. Never poll the clipboard.
use tauri::ipc::Response;

#[cfg(target_os = "linux")]
mod linux {
    use gtk::{gdk, glib, prelude::*};
    use std::{
        sync::{Arc, Mutex, mpsc},
        time::{Duration, Instant},
    };
    use tauri::{Manager, WebviewWindow, ipc::Response};

    #[derive(Clone, Default)]
    struct Paste(Arc<Mutex<Option<Instant>>>);
    pub fn install(window: &WebviewWindow) -> tauri::Result<()> {
        use gdk::{ModifierType as Mods, keys::constants as keys};
        let allowed = Paste::default();
        window.manage(allowed.clone());
        window.with_webview(move |view| {
            view.inner().connect_event(move |_, event| {
                if event.event_type() != gdk::EventType::KeyPress {
                    return glib::Propagation::Proceed;
                }
                let Some(key) = event.downcast_ref::<gdk::EventKey>() else {
                    return glib::Propagation::Proceed;
                };
                let mods = key.state();
                let paste = matches!(key.keyval(), keys::v | keys::V)
                    && mods.contains(Mods::CONTROL_MASK)
                    && !mods.intersects(Mods::MOD1_MASK | Mods::SUPER_MASK);
                #[cfg(debug_assertions)]
                if paste && std::env::var_os("OBOBSANG_RENDERER_TRACE").is_some() {
                    eprintln!("WEB native-paste")
                }
                if paste && let Ok(mut permit) = allowed.0.lock() {
                    *permit = Some(Instant::now());
                }
                glib::Propagation::Proceed
            });
        })?;
        Ok(())
    }

    pub async fn image(window: WebviewWindow) -> std::result::Result<Response, String> {
        let permitted = window.label() == "renderer"
            && window
                .state::<Paste>()
                .0
                .lock()
                .ok()
                .and_then(|mut v| v.take())
                .is_some_and(|time| time.elapsed() < Duration::from_secs(2));
        #[cfg(debug_assertions)]
        if std::env::var_os("OBOBSANG_RENDERER_TRACE").is_some() {
            eprintln!("WEB native-allowed {permitted}")
        }
        if !permitted {
            return Err("需要当前窗口内的粘贴操作".into());
        }
        let (tx, rx) = mpsc::sync_channel(1);
        window
            .run_on_main_thread(move || {
                let cb = gtk::Clipboard::get(&gdk::SELECTION_CLIPBOARD);
                cb.request_contents(&gdk::Atom::intern("image/png"), move |_, data| {
                    let image = if (8..=16 * 1024 * 1024).contains(&data.length())
                        && data.data_type().name().as_str() == "image/png"
                    {
                        data.data()
                    } else {
                        Vec::new()
                    };
                    let _ = tx.send(image);
                });
            })
            .map_err(|_| "系统剪贴板不可用".to_owned())?;
        let bytes = tauri::async_runtime::spawn_blocking(move || {
            rx.recv_timeout(Duration::from_secs(3)).unwrap_or_default()
        })
        .await
        .map_err(|_| "系统剪贴板读取失败".to_owned())?;
        #[cfg(debug_assertions)]
        if std::env::var_os("OBOBSANG_RENDERER_TRACE").is_some() {
            eprintln!("WEB native-loaded {}", !bytes.is_empty())
        }
        Ok(Response::new(bytes))
    }
}

#[cfg(target_os = "linux")]
pub use linux::install;
#[tauri::command]
pub async fn renderer_paste_image(
    window: tauri::WebviewWindow,
) -> std::result::Result<Response, String> {
    #[cfg(target_os = "linux")]
    return linux::image(window).await;
    #[cfg(not(target_os = "linux"))]
    {
        let _ = window;
        Ok(Response::new(Vec::new()))
    }
}
