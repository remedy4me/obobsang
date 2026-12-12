#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! A Tauri host for the original SiYuan desktop web renderer.
//! No HTTP listener, cloud credentials, Electron runtime or auxiliary Go process.
mod clipboard;
mod close;
mod media;
mod prefs;
mod recovery;
mod webdav;
mod window;
mod workspace;
use obobsang::{
    Store, renderer_config::RendererConfig, renderer_recent::RendererRecent,
    renderer_styles::RendererStyles,
};
use serde_json::{Value, json};
use std::{path::PathBuf, sync::Mutex};
use tauri::{Manager, State};

struct Kernel {
    notes: Store,
    journal: recovery::Journal,
    editors: obobsang::api::renderer::Editors,
    conf: RendererConfig,
    prefs: prefs::Prefs,
    recent: RendererRecent,
    styles: RendererStyles,
}
fn ok(data: Value) -> Value {
    json!({"code":0,"data":data,"msg":""})
}
fn failure(error: obobsang::Error) -> Value {
    use obobsang::Error;
    match error {
        Error::Invalid(_) | Error::Conflict => failed(&error.to_string()),
        Error::Api { code, msg, data } => json!({"code":code,"msg":msg,"data":data}),
        _ => failed("工作空间读写失败"),
    }
}
fn failed(message: &str) -> Value {
    json!({"code":-1,"data":null,"msg":message})
}
impl Kernel {
    fn dispatch(&mut self, path: &str, body: &Value) -> Value {
        if let Some(value) = self.conf.handle(path, body) {
            if path == "/api/system/getConf"
                || (path == "/api/setting/getSection" && body["namespace"] == "uiLayout")
            {
                return value
                    .and_then(|v| self.prefs.config(v))
                    .unwrap_or_else(failure);
            }
            return value.unwrap_or_else(failure);
        }
        if let Some(value) = self.prefs.handle(path, body) {
            return value.map(ok).unwrap_or_else(failure);
        }
        if let Some(value) = self.recent.handle(&self.notes, path, body) {
            return value.unwrap_or_else(failure);
        }
        if let Some(value) = self.styles.handle(path, body) {
            return value.unwrap_or_else(failure);
        }
        if let Some(response) = self.notes.renderer_tree(path, body, true) {
            return response;
        }
        match path {
            "/api/av/getAttributeViewRowSort"
            | "/api/av/getAttributeViewAddingBlockDefaultValues" => self
                .editors
                .view_preview(&self.notes, path, body)
                .unwrap_or_else(failure),
            "/api/av/setAttrViewGroup" => {
                let (write, refresh) = match self.editors.group_request(body) {
                    Ok(pair) => pair,
                    Err(error) => return failure(error),
                };
                let response = self.journal.submit(&self.notes, &mut self.editors, &write);
                if response["code"] != 0 {
                    return response;
                }
                self.editors
                    .render_view(&self.notes, &refresh)
                    .unwrap_or_else(failure)
            }
            "/api/av/renderAttributeView" => self
                .editors
                .render_view(&self.notes, body)
                .unwrap_or_else(failure),
            "/api/filetree/getDoc" if body.get("obobsangSession").is_some() => self
                .editors
                .open(&self.notes, body)
                .map(ok)
                .unwrap_or_else(failure),
            "/api/transactions" => self.journal.submit(&self.notes, &mut self.editors, body),
            "/api/obobsang/listRecovery" => self
                .journal
                .list(&self.notes)
                .map(ok)
                .unwrap_or_else(failure),
            "/api/obobsang/getRecovery" | "/api/obobsang/removeRecovery" => self
                .journal
                .read(&self.notes, body, path.ends_with("removeRecovery"))
                .map(ok)
                .unwrap_or_else(failure),
            "/api/transactions/undoState"
            | "/api/transactions/undo"
            | "/api/transactions/redo"
            | "/api/transactions/clearHistory" => self
                .editors
                .history(&self.notes, path, body)
                .unwrap_or_else(failure),
            "/api/block/migrateLegacyMindmaps" => self
                .notes
                .renderer_check_mindmaps(body)
                .map(ok)
                .unwrap_or_else(failure),
            "/api/obobsang/closeEditor" => {
                if let Some(session) = body["session"].as_str() {
                    self.editors.close(session)
                }
                ok(Value::Null)
            }
            "/api/bazaar/getInstalledPlugin" => ok(json!({"packages":[]})),
            "/api/sync/getBootSync" | "/api/notebook/touchEncryptedNotebooks" => ok(Value::Null),
            "/api/sync/getSyncCheckout" => {
                ok(json!({"kernelID":"obobsang","revision":0,"task":null}))
            }
            "/api/petal/loadPetals" => ok(json!([])),
            _ => self.notes.api(path, body),
        }
    }
}
#[tauri::command]
async fn renderer_request(
    window: tauri::WebviewWindow,
    app: tauri::AppHandle,
    path: String,
    body: Value,
) -> Result<Value, String> {
    if window.label() != "renderer"
        || path.len() > 128
        || !path.starts_with("/api/")
        || !path.bytes().all(|x| x.is_ascii_alphanumeric() || x == b'/')
    {
        return Ok(failed("接口路径无效"));
    }
    tauri::async_runtime::spawn_blocking(move || {
        let state: State<Mutex<Kernel>> = app.state();
        let mut kernel = state.lock().map_err(|_| "工作空间不可用".to_owned())?;
        let result = kernel.dispatch(&path, &body);
        #[cfg(debug_assertions)]
        if std::env::var_os("OBOBSANG_RENDERER_TRACE").is_some() {
            eprintln!("API {} {}", path, result["code"]);
        }
        Ok(result)
    })
    .await
    .map_err(|e| e.to_string())?
}
#[tauri::command]
fn renderer_report(text: String) {
    #[cfg(debug_assertions)]
    if std::env::var_os("OBOBSANG_RENDERER_TRACE").is_some()
        && matches!(
            text.as_str(),
            "bridge"
                | "DOM"
                | "session"
                | "error"
                | "rejection"
                | "resource"
                | "ready"
                | "paste"
                | "paste-files"
                | "paste-received"
                | "paste-denied"
                | "upload-open"
                | "upload-send"
                | "upload-ok"
                | "upload-failed"
                | "upload-error"
        )
    {
        eprintln!("WEB {text}");
    }
    let _ = text;
}
fn main() {
    tauri::Builder::default()
        .setup(|app| {
            let dir = match std::env::var_os("OBOBSANG_PROFILE") {
                Some(path) => PathBuf::from(path),
                None => app.path().app_local_data_dir()?.join("renderer"),
            };
            std::fs::create_dir_all(&dir)?;
            let cli_import = std::env::args_os()
                .skip(1)
                .any(|v| v == "--import-workspace");
            let profiles = workspace::Workspaces::open(&dir, cli_import)?;
            let dir = profiles.dir().to_owned();
            app.manage(profiles);
            let mut notes = Store::open(dir.join("notes.sqlite"))?;
            let mut args = std::env::args_os().skip(1);
            while let Some(arg) = args.next() {
                if arg == "--import-workspace" {
                    let path = PathBuf::from(args.next().ok_or("缺少工作空间目录")?);
                    notes.import_workspace(&path)?;
                }
            }
            notes.renderer_prepare()?;
            app.manage(Mutex::new(Kernel {
                notes,
                editors: Default::default(),
                journal: recovery::Journal::new(&dir)?,
                conf: RendererConfig::new(&dir)?,
                prefs: prefs::Prefs::new(&dir)?,
                recent: RendererRecent::new(&dir)?,
                styles: RendererStyles::new(&dir)?,
            }));
            let handle = app.handle().clone();
            let _window =
                tauri::WebviewWindowBuilder::from_config(app, &app.config().app.windows[0])?
                    .data_directory(dir.join("webview"))
                    .on_navigation(window::local)
                    .on_web_resource_request(move |req, response| {
                        media::resource(&handle, req, response)
                    })
                    .build()?;
            close::install(&_window);
            #[cfg(target_os = "linux")]
            clipboard::install(&_window)?;
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            renderer_request,
            renderer_report,
            media::renderer_upload,
            clipboard::renderer_paste_image,
            window::renderer_window,
            workspace::renderer_workspace,
            webdav::renderer_webdav_head,
            webdav::renderer_webdav_pull,
            webdav::renderer_webdav_restore,
            webdav::renderer_webdav_publish,
            close::renderer_close
        ])
        .run(tauri::generate_context!("renderer/tauri.conf.json"))
        .expect("无法启动原版界面");
}
