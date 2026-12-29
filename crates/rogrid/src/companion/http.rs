use std::sync::Arc;

use super::telemetry::*;
use axum::extract::ws::WebSocketUpgrade;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde_json::json;

use super::AppContext;
use super::ws::handle_studio_websocket;
use crate::constants;

pub(super) fn build_router(ctx: AppContext) -> Router {
    Router::new()
        .route(constants::COMPANION_WS_PATH, get(ws_route))
        .route(constants::PING_PATH, get(ping_route))
        .route(constants::STATUS_PATH, get(status_route))
        .route(constants::SCHEMA_PATH, get(schema_route))
        .route(constants::LIVE_ACTIVITY_PATH, get(activity_route))
        .route(constants::LIVE_STATE_PATH, get(state_route))
        .layer(middleware::from_fn_with_state(ctx.clone(), loopback_guard))
        .with_state(ctx)
}

async fn loopback_guard(State(ctx): State<AppContext>, req: Request, next: Next) -> Response {
    let headers = req.headers();
    let mut hosts = headers.get_all(header::HOST).iter();
    let valid = hosts
        .next()
        .and_then(|v| v.to_str().ok())
        .is_some_and(|h| is_allowed_loopback_host(h, ctx.port))
        && hosts.next().is_none();
    let mut response = if !valid {
        json_error(StatusCode::FORBIDDEN, "invalid Host header")
    } else if has_disallowed_browser_origin(headers) {
        json_error(StatusCode::FORBIDDEN, "disallowed Origin")
    } else {
        next.run(req).await
    };
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("no-store"),
    );
    response
}

fn json_error(status: StatusCode, message: &str) -> Response {
    (status, Json(json!({ "error": message }))).into_response()
}

fn is_allowed_loopback_host(host: &str, expected_port: u16) -> bool {
    let trimmed = host.trim();
    if trimmed.eq_ignore_ascii_case(&format!("127.0.0.1:{expected_port}"))
        || trimmed.eq_ignore_ascii_case(&format!("localhost:{expected_port}"))
    {
        return true;
    }
    expected_port == 80 && (trimmed == "127.0.0.1" || trimmed.eq_ignore_ascii_case("localhost"))
}

fn has_disallowed_browser_origin(headers: &HeaderMap) -> bool {
    // Companion serves only native Studio plugin and local CLI/MCP clients (never browser pages),
    // so any request carrying a browser `Origin` header is rejected to prevent cross-port CSWSH.
    let mut values = headers.get_all("sec-fetch-site").iter();
    headers.contains_key(header::ORIGIN)
        || values
            .next()
            .is_some_and(|v| v.to_str().map_or(true, |s| s.trim() != "none"))
        || values.next().is_some()
}

async fn ping_route(State(ctx): State<AppContext>) -> impl IntoResponse {
    Json(ctx.state.ping_response())
}

async fn status_route(State(ctx): State<AppContext>) -> impl IntoResponse {
    Json(ctx.state.status_response())
}

fn decode(text: &str) -> Result<String, String> {
    let mut bytes = Vec::new();
    let mut iter = text.bytes();
    while let Some(b) = iter.next() {
        bytes.push(match b {
            b'+' => b' ',
            b'%' => {
                let mut digit = || {
                    iter.next()
                        .and_then(|b| (b as char).to_digit(16))
                        .ok_or("Malformed percent escape.")
                };
                (digit()? * 16 + digit()?) as u8
            }
            _ => b,
        });
    }
    String::from_utf8(bytes).map_err(|_| "Invalid UTF-8.".into())
}
fn query<Q: Query>(req: &Request) -> Result<Q, String> {
    let mut args = json!({});
    if let Some(raw) = req.uri().query() {
        for pair in raw.split('&') {
            let (k, v) = pair.split_once('=').ok_or("Invalid query.")?;
            let k = decode(k)?;
            let v = decode(v)?;
            if args.get(&k).is_some() || v.is_empty() {
                return Err("Duplicate or empty query parameter.".into());
            }
            args[&k] = if matches!(k.as_str(), "event_id" | "after_id" | "limit") {
                if !v.bytes().all(|b| b.is_ascii_digit()) {
                    return Err("Expected an integer.".into());
                }
                json!(v.parse::<u64>().map_err(|_| "Invalid number.")?)
            } else {
                json!(v)
            };
        }
    }
    Q::parse(args)
}
fn response<T: serde::Serialize>(result: Result<T, String>) -> Response {
    match result {
        Ok(data) => Json(data).into_response(),
        Err(err) => json_error(StatusCode::BAD_REQUEST, &err),
    }
}
async fn schema_route(State(ctx): State<AppContext>, req: Request) -> Response {
    response(query(&req).and_then(|q| ctx.state.schema_response(&q)))
}
async fn activity_route(State(ctx): State<AppContext>, req: Request) -> Response {
    response(query(&req).and_then(|q| ctx.state.activity(&q)))
}
async fn state_route(State(ctx): State<AppContext>, req: Request) -> Response {
    response(query(&req).and_then(|q| ctx.state.state_page(&q)))
}

async fn ws_route(ws: WebSocketUpgrade, State(ctx): State<AppContext>) -> Response {
    let Ok(permit) = Arc::clone(&ctx.ws_limit).try_acquire_owned() else {
        return json_error(StatusCode::SERVICE_UNAVAILABLE, "companion server is busy");
    };
    ws.max_frame_size(constants::COMPANION_MAX_WS_FRAME_BYTES)
        .max_message_size(constants::COMPANION_MAX_WS_FRAME_BYTES)
        .on_upgrade(move |socket| async move {
            let _permit = permit;
            handle_studio_websocket(socket, ctx.state, ctx.shutdown_rx).await;
        })
}

#[cfg(test)]
mod tests {
    use super::is_allowed_loopback_host;

    #[test]
    fn validates_loopback_hosts() {
        assert!(is_allowed_loopback_host("127.0.0.1:34873", 34873));
        assert!(is_allowed_loopback_host("localhost:34873", 34873));
        assert!(!is_allowed_loopback_host("evil.example:34873", 34873));
        assert!(!is_allowed_loopback_host("127.0.0.1:9999", 34873));
    }
}
