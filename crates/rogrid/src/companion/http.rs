use std::sync::Arc;

use axum::extract::ws::WebSocketUpgrade;
use axum::extract::{Query, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;

use super::AppContext;
use super::ws::handle_studio_websocket;
use crate::constants;

pub(super) fn build_router(ctx: AppContext) -> Router {
    Router::new()
        .route(constants::COMPANION_WS_PATH, get(ws_route))
        .route("/v1/ping", get(ping_route))
        .route("/v1/status", get(status_route))
        .route("/v1/schema", get(schema_route))
        .layer(middleware::from_fn_with_state(ctx.clone(), loopback_guard))
        .with_state(ctx)
}

async fn loopback_guard(State(ctx): State<AppContext>, req: Request, next: Next) -> Response {
    let headers = req.headers();
    match headers.get(header::HOST).and_then(|v| v.to_str().ok()) {
        Some(host) if is_allowed_loopback_host(host, ctx.port) => {}
        _ => return json_error(StatusCode::FORBIDDEN, "invalid Host header"),
    }

    if has_disallowed_browser_origin(headers) {
        return json_error(StatusCode::FORBIDDEN, "disallowed Origin");
    }

    next.run(req).await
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
    headers.contains_key(header::ORIGIN)
}

async fn ping_route(State(ctx): State<AppContext>) -> impl IntoResponse {
    Json(ctx.state.ping_response())
}

async fn status_route(State(ctx): State<AppContext>) -> impl IntoResponse {
    Json(ctx.state.status_response())
}

#[derive(Debug, Deserialize)]
struct SchemaQuery {
    place: Option<String>,
}

async fn schema_route(State(ctx): State<AppContext>, Query(query): Query<SchemaQuery>) -> Response {
    let place = query.place.as_deref().filter(|s| !s.is_empty());
    match ctx.state.schema_response(place) {
        Ok(resp) => Json(resp).into_response(),
        Err(msg) => json_error(StatusCode::BAD_REQUEST, &msg),
    }
}

async fn ws_route(ws: WebSocketUpgrade, State(ctx): State<AppContext>) -> Response {
    let Ok(permit) = Arc::clone(&ctx.ws_limit).try_acquire_owned() else {
        return json_error(StatusCode::SERVICE_UNAVAILABLE, "companion server is busy");
    };
    ws.max_message_size(constants::COMPANION_MAX_WS_FRAME_BYTES)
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
