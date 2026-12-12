//! Explicit, read-only loopback interface for local integrations.
use axum::{
    Json, Router,
    body::to_bytes,
    extract::{Request, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
    routing::post,
};
use obobsang::Store;
use serde_json::{Value, json};
use std::{
    io::Write,
    net::Ipv4Addr,
    sync::{Arc, Mutex},
    time::Duration,
};
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

struct Service {
    store: Mutex<Store>,
    token: Zeroizing<String>,
    host: String,
}

fn error(status: StatusCode, msg: &'static str) -> Response {
    (status, Json(json!({"code":-1,"msg":msg,"data":null}))).into_response()
}

async fn query(State(service): State<Arc<Service>>, request: Request) -> Response {
    let headers = request.headers();
    if headers.contains_key(header::ORIGIN)
        || headers.get_all(header::HOST).iter().count() != 1
        || headers
            .get(header::HOST)
            .is_none_or(|value| value.as_bytes() != service.host.as_bytes())
    {
        return error(StatusCode::FORBIDDEN, "只允许本机客户端访问");
    }
    let access = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.as_bytes().strip_prefix(b"Token "));
    if headers.get_all(header::AUTHORIZATION).iter().count() != 1
        || !access.is_some_and(|bytes| bool::from(bytes.ct_eq(service.token.as_bytes())))
    {
        return error(StatusCode::UNAUTHORIZED, "需要有效的本机接口令牌");
    }
    let path = request.uri().path().to_owned();
    let body =
        match tokio::time::timeout(Duration::from_secs(5), to_bytes(request.into_body(), 65536))
            .await
        {
            Ok(Ok(body)) => body,
            Ok(Err(_)) => return error(StatusCode::PAYLOAD_TOO_LARGE, "请求体不能超过 64 KiB"),
            Err(_) => return error(StatusCode::REQUEST_TIMEOUT, "读取请求超时"),
        };
    let input = if body.is_empty() {
        json!({})
    } else {
        match serde_json::from_slice(&body) {
            Ok(value @ Value::Object(_)) => value,
            _ => return error(StatusCode::BAD_REQUEST, "请输入 JSON 对象"),
        }
    };
    let result = tokio::task::spawn_blocking(move || {
        service
            .store
            .lock()
            .ok()
            .map(|store| store.api(&path, &input))
    })
    .await;
    match result {
        Ok(Some(data)) => ([(header::CACHE_CONTROL, "no-store")], Json(data)).into_response(),
        _ => error(StatusCode::INTERNAL_SERVER_ERROR, "数据库读取失败"),
    }
}

pub fn serve(
    store: Store,
    port: u16,
    token: Zeroizing<String>,
) -> Result<(), Box<dyn std::error::Error>> {
    if !(32..=512).contains(&token.len()) || !token.bytes().all(|b| b.is_ascii_graphic()) {
        return Err("请从标准输入传入 32 至 512 字节的高强度可打印 ASCII 令牌，不含空格".into());
    }
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .max_blocking_threads(4)
        .build()?
        .block_on(async {
            let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await?;
            let host = listener.local_addr()?.to_string();
            let service = Arc::new(Service {
                store: Mutex::new(store),
                token,
                host: host.clone(),
            });
            let app = Router::new()
                .route("/api/{*path}", post(query))
                .with_state(service);
            println!("http://{host}");
            std::io::stdout().flush()?;
            axum::serve(listener, app).await?;
            Ok(())
        })
}
