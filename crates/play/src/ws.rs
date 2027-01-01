//! RFC 6455 WebSocket upgrade over axum/hyper using `async-tungstenite`.

use std::future::Future;

use async_tungstenite::WebSocketStream;
use async_tungstenite::tokio::TokioAdapter;
use axum::body::Body;
use axum::extract::Request;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use base64::Engine as _;
use hyper::upgrade::Upgraded;
use hyper_util::rt::TokioIo;
use sha1::{Digest, Sha1};
use tungstenite::protocol::Role;

pub type ServerSocket = WebSocketStream<TokioAdapter<TokioIo<Upgraded>>>;

const WS_GUID: &[u8] = b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

/// Validates the WebSocket upgrade request, spawns `on_socket`, and returns `101 Switching
/// Protocols` (or `400 Bad Request` if the headers are not a valid WebSocket handshake).
pub fn upgrade<F, Fut>(req: Request, on_socket: F) -> Response
where
    F: FnOnce(ServerSocket) -> Fut + Send + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    let headers = req.headers();
    let is_upgrade = headers
        .get(header::UPGRADE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.eq_ignore_ascii_case("websocket"));
    let has_conn_upgrade = headers
        .get(header::CONNECTION)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| {
            v.split(',')
                .any(|part| part.trim().eq_ignore_ascii_case("upgrade"))
        });
    let Some(key) = headers
        .get("sec-websocket-key")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|k| !k.is_empty())
    else {
        return (StatusCode::BAD_REQUEST, "missing sec-websocket-key").into_response();
    };
    if !is_upgrade || !has_conn_upgrade {
        return (StatusCode::BAD_REQUEST, "not a websocket upgrade request").into_response();
    }

    let mut sha1 = Sha1::new();
    sha1.update(key.as_bytes());
    sha1.update(WS_GUID);
    let accept = base64::engine::general_purpose::STANDARD.encode(sha1.finalize());
    let Ok(accept_val) = HeaderValue::from_str(&accept) else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };

    let on_upgrade = hyper::upgrade::on(req);
    tokio::spawn(async move {
        if let Ok(upgraded) = on_upgrade.await {
            let io = TokioAdapter::new(TokioIo::new(upgraded));
            let socket = WebSocketStream::from_raw_socket(io, Role::Server, None).await;
            on_socket(socket).await;
        }
    });

    Response::builder()
        .status(StatusCode::SWITCHING_PROTOCOLS)
        .header(header::UPGRADE, "websocket")
        .header(header::CONNECTION, "Upgrade")
        .header("sec-websocket-accept", accept_val)
        .body(Body::empty())
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}
