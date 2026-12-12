//! Only decode images already authorized by this profile. Native paths never
//! enter the browser and uploaded bytes are not JSON-encoded or written to temp.
use crate::{Kernel, failed, failure};
use obobsang::{Error, Result};
use serde::Deserialize;
use serde_json::Value;
use std::{borrow::Cow, sync::Mutex};
use tauri::{
    Manager,
    http::{Method, Request, Response, header},
    ipc::InvokeBody,
};
const BAD: Error = Error::Invalid("图片上传数据无效");
const MAX: usize = 32 * 1024 * 1024;
const META: usize = 64 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Part {
    name: String,
    size: usize,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Batch {
    id: String,
    session: String,
    files: Vec<Part>,
}
type Files = Vec<(String, Vec<u8>)>;
fn unpack(payload: &[u8]) -> Result<(String, String, Files)> {
    if payload.len() > MAX + META + 4 {
        return Err(BAD);
    }
    let (len, bytes) = payload.split_at_checked(4).ok_or(BAD)?;
    let size = u32::from_le_bytes(len.try_into().map_err(|_| BAD)?) as usize;
    if size > META {
        return Err(BAD);
    }
    let (json, mut data) = bytes.split_at_checked(size).ok_or(BAD)?;
    let batch: Batch = serde_json::from_slice(json).map_err(|_| BAD)?;
    if !(1..=32).contains(&batch.files.len())
        || data.len() > MAX
        || batch.id.len() != 22
        || batch.session.len() > 96
    {
        return Err(BAD);
    }
    let mut files = Vec::new();
    for item in batch.files {
        if !(1..=MAX / 2).contains(&item.size) || item.name.len() > 1024 {
            return Err(BAD);
        }
        let (part, rest) = data.split_at_checked(item.size).ok_or(BAD)?;
        files.push((item.name, part.to_vec()));
        data = rest;
    }
    if !data.is_empty() {
        return Err(BAD);
    }
    Ok((batch.id, batch.session, files))
}

#[tauri::command]
pub async fn renderer_upload(
    window: tauri::WebviewWindow,
    request: tauri::ipc::Request<'_>,
) -> std::result::Result<Value, String> {
    if window.label() != "renderer" {
        return Ok(failed("当前窗口不能上传图片"));
    }
    let InvokeBody::Raw(bytes) = request.body() else {
        return Ok(failure(BAD));
    };
    let (id, session, files) = match unpack(bytes) {
        Ok(parts) => parts,
        Err(error) => return Ok(failure(error)),
    };
    tauri::async_runtime::spawn_blocking(move || {
        let state = window.state::<Mutex<Kernel>>();
        let Ok(kernel) = state.lock() else {
            return failed("工作空间不可用");
        };
        kernel
            .editors
            .verify_open(&kernel.notes, &session, &id)
            .and_then(|()| kernel.notes.renderer_upload(&id, files))
            .unwrap_or_else(failure)
    })
    .await
    .map_err(|_| "图片上传失败".to_owned())
}

fn path(uri: &str) -> Option<Cow<'_, str>> {
    let relative = uri
        .strip_prefix("/stage/build/desktop/")
        .or_else(|| uri.strip_prefix('/'))?;
    if !relative.starts_with("assets/") || relative.len() > 4096 {
        return None;
    }
    let decoded = percent_encoding::percent_decode_str(relative)
        .decode_utf8()
        .ok()?;
    if decoded.contains(['\\', '%', '\0'])
        || decoded.split('/').any(|s| matches!(s, "" | "." | ".."))
    {
        return None;
    }
    Some(decoded)
}
pub fn resource(
    app: &tauri::AppHandle,
    request: Request<Vec<u8>>,
    response: &mut Response<Cow<'static, [u8]>>,
) {
    let uri = request.uri().path();
    if !uri.starts_with("/assets/") && !uri.starts_with("/stage/build/desktop/assets/") {
        return;
    }
    let image = path(uri)
        .filter(|_| request.method() == Method::GET)
        .and_then(|key| {
            app.state::<Mutex<Kernel>>()
                .lock()
                .ok()?
                .notes
                .renderer_asset(&key)
                .ok()
        });
    let (status, mime, body) = match image {
        Some((mime, body)) => (200, mime, body),
        None => (404, "text/plain".to_owned(), vec![]),
    };
    #[cfg(debug_assertions)]
    if std::env::var_os("OBOBSANG_RENDERER_TRACE").is_some() {
        eprintln!("IMAGE {status}")
    }
    *response = Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, mime)
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
        .header(header::CACHE_CONTROL, "no-store")
        .header(
            header::CONTENT_SECURITY_POLICY,
            "default-src 'none'; sandbox",
        )
        .body(Cow::Owned(body))
        .expect("static image response");
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn decode_image_urls_once() {
        assert_eq!(path("/assets/%E4%B8%AD.png").unwrap(), "assets/中.png");
        assert_eq!(
            path("/stage/build/desktop/assets/a%20b.png").unwrap(),
            "assets/a b.png"
        );
        for uri in [
            "/assets/%2e%2e/x",
            "/assets/..%2fx",
            "/assets/%252e%252e/x",
            "/assets/x%5cy",
            "/etc/private",
            "/assets//b",
        ] {
            assert!(path(uri).is_none())
        }
    }
    #[test]
    fn upload_manifest_and_contents_must_agree() {
        let manifest=br#"{"session":"test","id":"20261020123000-d005000","files":[{"name":"one.png","size":3},{"name":"two.png","size":1}]}"#;
        let mut frame = (manifest.len() as u32).to_le_bytes().to_vec();
        frame.extend(manifest);
        frame.extend(b"abc");
        assert!(unpack(&frame).is_err());
        frame.push(1);
        assert_eq!(unpack(&frame).unwrap().2[1].1, [1]);
        frame.push(2);
        assert!(unpack(&frame).is_err());
    }
}
