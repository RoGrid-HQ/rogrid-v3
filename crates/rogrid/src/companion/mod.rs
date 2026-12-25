pub mod lockfile;
pub mod state;

use std::fmt;
use std::io;
use std::net::{SocketAddr, TcpListener as StdTcpListener};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use axum::Json;
use axum::Router;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use futures_util::{SinkExt, StreamExt};
use hyper::server::conn::http1;
use hyper_util::rt::{TokioIo, TokioTimer};
use hyper_util::service::TowerToHyperService;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::{Semaphore, mpsc, watch};
use tokio::task::JoinSet;
use tokio::time::Instant;

use crate::config::ProjectConfig;
use crate::constants;
use lockfile::CompanionLockfile;
use state::{CompanionState, OutboundCommand, SessionReject, StudioSession};

#[derive(Debug)]
pub enum CompanionStartError {
    AddrInUse { port: u16 },
    Other(String),
}

impl CompanionStartError {
    pub fn hint(&self) -> Option<&'static str> {
        match self {
            Self::AddrInUse { .. } => {
                Some("another `rogrid dev` may be running, or pass `--port <port>`")
            }
            Self::Other(_) => None,
        }
    }
}

impl fmt::Display for CompanionStartError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AddrInUse { port } => {
                write!(
                    f,
                    "port {port} is already in use — Studio Companion not started"
                )
            }
            Self::Other(msg) => write!(f, "{msg}"),
        }
    }
}

impl std::error::Error for CompanionStartError {}

#[derive(Clone)]
struct AppContext {
    port: u16,
    state: Arc<CompanionState>,
    ws_limit: Arc<Semaphore>,
    shutdown_rx: watch::Receiver<bool>,
}

pub struct CompanionServer {
    port: u16,
    project_root: PathBuf,
    lockfile_path: PathBuf,
    lockfile: CompanionLockfile,
    state: Arc<CompanionState>,
    shutdown_tx: watch::Sender<bool>,
    server_thread: Option<JoinHandle<()>>,
}

impl CompanionServer {
    pub fn start(
        project_root: &Path,
        config: &ProjectConfig,
        requested_port: u16,
    ) -> Result<Self, CompanionStartError> {
        let addr = SocketAddr::from(([127, 0, 0, 1], requested_port));
        let std_listener = StdTcpListener::bind(addr).map_err(|err| {
            if err.kind() == io::ErrorKind::AddrInUse {
                CompanionStartError::AddrInUse {
                    port: requested_port,
                }
            } else {
                CompanionStartError::Other(format!(
                    "failed to bind companion server on 127.0.0.1:{requested_port}: {err}"
                ))
            }
        })?;
        std_listener.set_nonblocking(true).map_err(|err| {
            CompanionStartError::Other(format!("failed to configure companion listener: {err}"))
        })?;

        let actual_port = std_listener
            .local_addr()
            .map_err(|err| {
                CompanionStartError::Other(format!("failed to read bound companion port: {err}"))
            })?
            .port();

        let canonical_root = lockfile::canonical_project_root(project_root);
        let state = Arc::new(CompanionState::new(canonical_root.clone(), config));

        let lockfile = CompanionLockfile {
            protocol_version: constants::COMPANION_PROTOCOL_VERSION,
            port: actual_port,
            pid: std::process::id(),
            project: config.project.name.clone(),
            project_root: canonical_root,
            places: config.places.keys().cloned().collect(),
        };
        let lockfile_path = project_root
            .join(config.out_dir_path())
            .join(constants::COMPANION_LOCKFILE_NAME);
        lockfile
            .write_to(project_root, &lockfile_path)
            .map_err(|err| {
                CompanionStartError::Other(format!(
                    "failed to write `{}`: {err}",
                    lockfile_path.display()
                ))
            })?;

        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("rogrid-companion")
            .enable_io()
            .enable_time()
            .build()
            .map_err(|err| {
                CompanionStartError::Other(format!("failed to start companion runtime: {err}"))
            })?;

        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let http_limit = Arc::new(Semaphore::new(constants::COMPANION_MAX_CONNECTIONS));
        let ctx = AppContext {
            port: actual_port,
            state: Arc::clone(&state),
            ws_limit: Arc::new(Semaphore::new(constants::COMPANION_MAX_CONNECTIONS)),
            shutdown_rx: shutdown_rx.clone(),
        };

        let server_thread = thread::spawn(move || {
            runtime.block_on(async move {
                let Ok(listener) = TcpListener::from_std(std_listener) else {
                    return;
                };
                let app = build_router(ctx);
                let mut wait_shutdown = shutdown_rx.clone();
                let mut conn_tasks: JoinSet<()> = JoinSet::new();

                loop {
                    while conn_tasks.try_join_next().is_some() {}

                    let accepted = tokio::select! {
                        _ = wait_shutdown.wait_for(|&v| v) => break,
                        res = listener.accept() => res,
                    };

                    let Ok((stream, _addr)) = accepted else {
                        continue;
                    };

                    let Ok(http_permit) = Arc::clone(&http_limit).try_acquire_owned() else {
                        drop(stream);
                        continue;
                    };

                    let service = TowerToHyperService::new(app.clone());
                    let mut conn_shutdown = shutdown_rx.clone();

                    conn_tasks.spawn(async move {
                        let _permit = http_permit;
                        let io = TokioIo::new(stream);
                        let mut builder = http1::Builder::new();
                        builder
                            .timer(TokioTimer::new())
                            .header_read_timeout(Duration::from_secs(
                                constants::COMPANION_HEADER_READ_TIMEOUT_SECS,
                            ))
                            .max_buf_size(constants::COMPANION_MAX_HEADER_BYTES);
                        let conn = builder.serve_connection(io, service).with_upgrades();
                        tokio::pin!(conn);

                        tokio::select! {
                            _ = &mut conn => {}
                            _ = wait_for_shutdown(&mut conn_shutdown) => {
                                conn.as_mut().graceful_shutdown();
                                let _ = tokio::time::timeout(
                                    Duration::from_secs(constants::COMPANION_SHUTDOWN_TIMEOUT_SECS),
                                    &mut conn,
                                )
                                .await;
                            }
                        }
                    });
                }

                let drain = async { while conn_tasks.join_next().await.is_some() {} };
                if tokio::time::timeout(
                    Duration::from_secs(constants::COMPANION_SHUTDOWN_TIMEOUT_SECS),
                    drain,
                )
                .await
                .is_err()
                {
                    conn_tasks.abort_all();
                }
            });
            runtime.shutdown_timeout(Duration::from_secs(
                constants::COMPANION_SHUTDOWN_TIMEOUT_SECS,
            ));
        });

        Ok(Self {
            port: actual_port,
            project_root: project_root.to_path_buf(),
            lockfile_path,
            lockfile,
            state,
            shutdown_tx,
            server_thread: Some(server_thread),
        })
    }

    pub fn sync_lockfile(&mut self, config: &ProjectConfig) {
        let new_path = self
            .project_root
            .join(config.out_dir_path())
            .join(constants::COMPANION_LOCKFILE_NAME);
        let updated = CompanionLockfile {
            protocol_version: constants::COMPANION_PROTOCOL_VERSION,
            port: self.port,
            pid: self.lockfile.pid,
            project: config.project.name.clone(),
            project_root: self.lockfile.project_root.clone(),
            places: config.places.keys().cloned().collect(),
        };
        if new_path == self.lockfile_path && updated == self.lockfile {
            return;
        }
        if new_path != self.lockfile_path {
            self.lockfile.remove_if_owned(&self.lockfile_path);
        }
        if updated.write_to(&self.project_root, &new_path).is_ok() {
            self.lockfile_path = new_path;
            self.lockfile = updated;
        }
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn state(&self) -> &Arc<CompanionState> {
        &self.state
    }

    pub fn shutdown(&mut self) {
        self.lockfile.remove_if_owned(&self.lockfile_path);
        let _ = self.shutdown_tx.send(true);
        if let Some(handle) = self.server_thread.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for CompanionServer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn build_router(ctx: AppContext) -> Router {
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

pub(crate) fn is_allowed_loopback_host(host: &str, expected_port: u16) -> bool {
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

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StudioHelloPayload {
    #[serde(default)]
    protocol_version: Option<u32>,
    instance_id: String,
    mode: String,
    #[serde(default)]
    project: Option<String>,
    #[serde(default)]
    place: Option<String>,
    #[serde(default)]
    place_id: i64,
    #[serde(default)]
    game_id: i64,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum WsClientMessage {
    Hello(StudioHelloPayload),
    Identity(StudioHelloPayload),
    Ping,
}

fn rejected_frame(reason: &str, retryable: bool) -> Message {
    Message::Text(
        json!({
            "type": "rejected",
            "reason": reason,
            "message": reason,
            "retryable": retryable,
        })
        .to_string()
        .into(),
    )
}

fn accepted_frame(state: &CompanionState, resolved_place: Option<&str>) -> Message {
    let mut payload = json!({
        "type": "accepted",
        "protocolVersion": constants::COMPANION_PROTOCOL_VERSION,
        "server": state.ping_response(),
    });
    if let Some(place) = resolved_place {
        payload["resolvedPlace"] = Value::String(place.to_string());
    }
    Message::Text(payload.to_string().into())
}

async fn wait_for_shutdown(rx: &mut watch::Receiver<bool>) {
    let _ = rx.wait_for(|&v| v).await;
}

fn validate_session_field(label: &str, value: &str) -> Result<(), SessionReject> {
    if value.len() > constants::COMPANION_MAX_SESSION_FIELD_BYTES {
        return Err(SessionReject {
            reason: format!(
                "invalid hello: `{label}` exceeds maximum length of {} bytes",
                constants::COMPANION_MAX_SESSION_FIELD_BYTES
            ),
            retryable: false,
        });
    }
    if value.chars().any(char::is_control) {
        return Err(SessionReject {
            reason: format!("invalid hello: `{label}` contains control characters"),
            retryable: false,
        });
    }
    Ok(())
}

fn validate_hello_payload(payload: &StudioHelloPayload) -> Result<(), SessionReject> {
    if payload.instance_id.trim().is_empty() {
        return Err(SessionReject {
            reason: "invalid hello: missing `instanceId`".to_string(),
            retryable: false,
        });
    }
    validate_session_field("instanceId", &payload.instance_id)?;
    if !constants::COMPANION_ALLOWED_MODES.contains(&payload.mode.as_str()) {
        return Err(SessionReject {
            reason: format!("invalid hello: unsupported Studio mode `{}`", payload.mode),
            retryable: false,
        });
    }
    if let Some(proj) = payload.project.as_deref() {
        validate_session_field("project", proj)?;
    }
    if let Some(place) = payload.place.as_deref() {
        validate_session_field("place", place)?;
    }
    Ok(())
}

async fn handle_studio_websocket(
    socket: WebSocket,
    state: Arc<CompanionState>,
    mut shutdown_rx: watch::Receiver<bool>,
) {
    let (mut ws_tx, mut ws_rx) = socket.split();
    let conn_id = state.next_connection_id();
    let (outbound_tx, mut outbound_rx) = mpsc::unbounded_channel::<OutboundCommand>();
    let mut compile_rx = state.subscribe_compile_updates();

    // Step 1: Strict handshake — wait for a valid `hello` within one absolute deadline
    // so repeated Ping/Pong frames cannot extend the handshake window indefinitely.
    let handshake_deadline =
        Instant::now() + Duration::from_secs(constants::COMPANION_HANDSHAKE_TIMEOUT_SECS);
    let first_text = loop {
        let next_msg = tokio::select! {
            _ = wait_for_shutdown(&mut shutdown_rx) => {
                let _ = ws_tx.send(Message::Close(None)).await;
                return;
            }
            res = tokio::time::timeout_at(handshake_deadline, ws_rx.next()) => res,
        };
        match next_msg {
            Err(_) => {
                let _ = ws_tx
                    .send(rejected_frame(
                        "handshake timed out waiting for hello",
                        true,
                    ))
                    .await;
                let _ = ws_tx.send(Message::Close(None)).await;
                return;
            }
            Ok(Some(Ok(Message::Text(text)))) => break text.to_string(),
            Ok(Some(Ok(Message::Ping(data)))) => {
                if ws_tx.send(Message::Pong(data)).await.is_err() {
                    return;
                }
            }
            Ok(Some(Ok(Message::Pong(_)))) => continue,
            Ok(Some(Ok(Message::Close(_)))) | Ok(None) | Ok(Some(Err(_))) => return,
            Ok(Some(Ok(Message::Binary(_)))) => {
                let _ = ws_tx
                    .send(rejected_frame(
                        "binary frames are not supported; expected JSON hello",
                        false,
                    ))
                    .await;
                let _ = ws_tx.send(Message::Close(None)).await;
                return;
            }
        }
    };

    let hello_payload = match serde_json::from_str::<WsClientMessage>(&first_text) {
        Ok(WsClientMessage::Hello(payload)) => payload,
        _ => {
            let _ = ws_tx
                .send(rejected_frame(
                    "invalid handshake: first message must be a valid `hello` payload",
                    false,
                ))
                .await;
            let _ = ws_tx.send(Message::Close(None)).await;
            return;
        }
    };

    if let Err(reject) = validate_hello_payload(&hello_payload) {
        let _ = ws_tx
            .send(rejected_frame(&reject.reason, reject.retryable))
            .await;
        let _ = ws_tx.send(Message::Close(None)).await;
        return;
    }

    let (resolved_project, resolved_place) = match state.validate_and_resolve_session(
        hello_payload.protocol_version,
        hello_payload.project.as_deref(),
        hello_payload.place.as_deref(),
        hello_payload.place_id,
    ) {
        Ok(resolved) => resolved,
        Err(reject) => {
            let _ = ws_tx
                .send(rejected_frame(&reject.reason, reject.retryable))
                .await;
            let _ = ws_tx.send(Message::Close(None)).await;
            return;
        }
    };

    let mut registered_id = hello_payload.instance_id.clone();
    if !state.upsert_session(
        conn_id,
        outbound_tx.clone(),
        StudioSession {
            instance_id: hello_payload.instance_id,
            mode: hello_payload.mode,
            project: resolved_project,
            place: resolved_place.clone(),
            place_id: hello_payload.place_id,
            game_id: hello_payload.game_id,
            transport: "websocket".to_string(),
            connected_at_ms: 0,
            last_seen_ms: 0,
        },
    ) {
        let _ = ws_tx
            .send(rejected_frame("too many connected Studio sessions", true))
            .await;
        let _ = ws_tx.send(Message::Close(None)).await;
        return;
    }

    if ws_tx
        .send(accepted_frame(&state, resolved_place.as_deref()))
        .await
        .is_err()
    {
        state.remove_session(&registered_id, conn_id);
        return;
    }

    // Step 2: Event-driven session loop (zero polling) with idle timeout.
    let idle_duration = Duration::from_secs(constants::COMPANION_IDLE_TIMEOUT_SECS);
    let idle_sleep = tokio::time::sleep(idle_duration);
    tokio::pin!(idle_sleep);

    loop {
        tokio::select! {
            _ = wait_for_shutdown(&mut shutdown_rx) => {
                break;
            }
            _ = &mut idle_sleep => {
                break;
            }
            cmd = outbound_rx.recv() => {
                match cmd {
                    Some(OutboundCommand::Text(text)) => {
                        if ws_tx.send(Message::Text(text.into())).await.is_err() {
                            break;
                        }
                    }
                    Some(OutboundCommand::Reject { reason, retryable }) => {
                        let _ = ws_tx.send(rejected_frame(&reason, retryable)).await;
                        break;
                    }
                    Some(OutboundCommand::Close) | None => break,
                }
            }
            update = compile_rx.recv() => {
                match update {
                    Ok(server_info) => {
                        let msg = json!({
                            "type": "compile_status",
                            "server": server_info,
                        })
                        .to_string();
                        if ws_tx.send(Message::Text(msg.into())).await.is_err() {
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        let msg = json!({
                            "type": "compile_status",
                            "server": state.ping_response(),
                        })
                        .to_string();
                        if ws_tx.send(Message::Text(msg.into())).await.is_err() {
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
            inbound = ws_rx.next() => {
                idle_sleep.as_mut().reset(Instant::now() + idle_duration);
                match inbound {
                    Some(Ok(Message::Text(text))) => {
                        match serde_json::from_str::<WsClientMessage>(&text) {
                            Ok(WsClientMessage::Hello(payload))
                            | Ok(WsClientMessage::Identity(payload)) => {
                                if let Err(reject) = validate_hello_payload(&payload) {
                                    let _ = ws_tx
                                        .send(rejected_frame(&reject.reason, reject.retryable))
                                        .await;
                                    break;
                                }
                                let (res_proj, res_place) = match state.validate_and_resolve_session(
                                    payload.protocol_version,
                                    payload.project.as_deref(),
                                    payload.place.as_deref(),
                                    payload.place_id,
                                ) {
                                    Ok(r) => r,
                                    Err(reject) => {
                                        let _ = ws_tx
                                            .send(rejected_frame(&reject.reason, reject.retryable))
                                            .await;
                                        break;
                                    }
                                };
                                if registered_id != payload.instance_id {
                                    state.remove_session(&registered_id, conn_id);
                                    registered_id = payload.instance_id.clone();
                                }
                                if !state.upsert_session(
                                    conn_id,
                                    outbound_tx.clone(),
                                    StudioSession {
                                        instance_id: payload.instance_id,
                                        mode: payload.mode,
                                        project: res_proj,
                                        place: res_place.clone(),
                                        place_id: payload.place_id,
                                        game_id: payload.game_id,
                                        transport: "websocket".to_string(),
                                        connected_at_ms: 0,
                                        last_seen_ms: 0,
                                    },
                                ) {
                                    let _ = ws_tx
                                        .send(rejected_frame("too many connected Studio sessions", true))
                                        .await;
                                    break;
                                }
                                if ws_tx
                                    .send(accepted_frame(&state, res_place.as_deref()))
                                    .await
                                    .is_err()
                                {
                                    break;
                                }
                            }
                            Ok(WsClientMessage::Ping) => {
                                state.touch_session(&registered_id, conn_id);
                                if ws_tx
                                    .send(Message::Text(json!({ "type": "pong" }).to_string().into()))
                                    .await
                                    .is_err()
                                {
                                    break;
                                }
                            }
                            Err(_) => {
                                let _ = ws_tx
                                    .send(Message::Text(
                                        json!({
                                            "type": "error",
                                            "message": "malformed or unknown WebSocket message",
                                        })
                                        .to_string()
                                        .into(),
                                    ))
                                    .await;
                            }
                        }
                    }
                    Some(Ok(Message::Ping(data))) => {
                        state.touch_session(&registered_id, conn_id);
                        if ws_tx.send(Message::Pong(data)).await.is_err() {
                            break;
                        }
                    }
                    Some(Ok(Message::Pong(_))) => {
                        state.touch_session(&registered_id, conn_id);
                    }
                    Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                    Some(Ok(Message::Binary(_))) => {}
                }
            }
        }
    }

    state.remove_session(&registered_id, conn_id);
    let _ = ws_tx.send(Message::Close(None)).await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpStream;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "rogrid-companion-{label}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn build_masked_text_frame(text: &str) -> Vec<u8> {
        let bytes = text.as_bytes();
        let mask = [0x11, 0x22, 0x33, 0x44];
        let mut frame = vec![0x81];
        if bytes.len() < 126 {
            frame.push(0x80 | (bytes.len() as u8));
        } else {
            frame.push(0x80 | 126);
            frame.extend_from_slice(&(bytes.len() as u16).to_be_bytes());
        }
        frame.extend_from_slice(&mask);
        for (i, b) in bytes.iter().enumerate() {
            frame.push(b ^ mask[i % 4]);
        }
        frame
    }

    #[test]
    fn validates_loopback_hosts() {
        assert!(is_allowed_loopback_host("127.0.0.1:34873", 34873));
        assert!(is_allowed_loopback_host("localhost:34873", 34873));
        assert!(!is_allowed_loopback_host("evil.example:34873", 34873));
        assert!(!is_allowed_loopback_host("127.0.0.1:9999", 34873));
    }

    #[test]
    fn websocket_handshake_accepts_rejects_and_preserves_reconnect_sessions() {
        let dir = unique_temp_dir("ws-multiplace");
        let cfg = crate::config::parse_str(
            r#"
[project]
name = "arena-game"

[places.lobby]
groups = ["shared_ui"]

[places.arena]
groups = ["shared_ui"]
"#,
        )
        .unwrap();

        let mut server = CompanionServer::start(&dir, &cfg, 0).unwrap();
        let port = server.port();

        let handshake = format!(
            "GET /v1/ws HTTP/1.1\r\n\
             Host: 127.0.0.1:{port}\r\n\
             Upgrade: websocket\r\n\
             Connection: Upgrade\r\n\
             Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
             Sec-WebSocket-Version: 13\r\n\r\n"
        );

        let open_ws = || {
            let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            s.write_all(handshake.as_bytes()).unwrap();
            let mut b = [0u8; 1024];
            let n = s.read(&mut b).unwrap();
            assert!(String::from_utf8_lossy(&b[..n]).contains("101 Switching Protocols"));
            s
        };

        // 1. Valid `hello` receives `accepted` (not premature `welcome`) and registers session.
        let mut ws_client = open_ws();
        let hello = json!({
            "type": "hello",
            "protocolVersion": constants::COMPANION_PROTOCOL_VERSION,
            "instanceId": "studio-lobby-1",
            "mode": "edit",
            "project": "arena-game",
            "place": "lobby",
            "placeId": 0,
            "gameId": 0
        })
        .to_string();
        ws_client
            .write_all(&build_masked_text_frame(&hello))
            .unwrap();

        let mut resp_buf = [0u8; 2048];
        let n = ws_client.read(&mut resp_buf).unwrap();
        let reply = String::from_utf8_lossy(&resp_buf[..n]);
        assert!(
            reply.contains("\"type\":\"accepted\""),
            "expected accepted frame, got: {reply}"
        );
        assert!(
            !reply.contains("\"type\":\"welcome\""),
            "server must not send premature welcome frame: {reply}"
        );

        // Ping updates last_seen_ms and returns pong.
        ws_client
            .write_all(&build_masked_text_frame(r#"{"type":"ping"}"#))
            .unwrap();
        let n = ws_client.read(&mut resp_buf).unwrap();
        assert!(String::from_utf8_lossy(&resp_buf[..n]).contains("\"type\":\"pong\""));

        // Direct per-session outbound push works cleanly.
        assert!(
            server
                .state()
                .send_to_session("studio-lobby-1", r#"{"type":"custom_push"}"#.to_string())
        );
        let n = ws_client.read(&mut resp_buf).unwrap();
        assert!(String::from_utf8_lossy(&resp_buf[..n]).contains("custom_push"));

        // Closing the WebSocket removes the session immediately.
        drop(ws_client);
        let mut removed = false;
        for _ in 0..40 {
            if server.state().status_response().sessions.is_empty() {
                removed = true;
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        assert!(removed, "expected session to be removed on WS close");

        // 2. Malformed hello gets an explicit `rejected` frame with `retryable: false`.
        let mut bad_ws = open_ws();
        bad_ws
            .write_all(&build_masked_text_frame(r#"{"type":"hello"}"#))
            .unwrap();
        let n = bad_ws.read(&mut resp_buf).unwrap();
        let bad_reply = String::from_utf8_lossy(&resp_buf[..n]);
        assert!(
            bad_reply.contains("\"type\":\"rejected\"")
                && bad_reply.contains("\"retryable\":false"),
            "expected permanent rejection for incomplete hello, got: {bad_reply}"
        );

        // 3. Reconnect race: an old socket closing after a new socket reuses the same `instanceId`
        //    must NOT delete the live new session.
        let open_and_hello = |place: &str| {
            let mut s = open_ws();
            let payload = json!({
                "type": "hello",
                "protocolVersion": constants::COMPANION_PROTOCOL_VERSION,
                "instanceId": "studio-reconnect",
                "mode": "edit",
                "project": "arena-game",
                "place": place,
                "placeId": 0,
                "gameId": 0
            })
            .to_string();
            s.write_all(&build_masked_text_frame(&payload)).unwrap();
            s
        };

        let old_ws = open_and_hello("lobby");
        for _ in 0..40 {
            if server.state().status_response().sessions.len() == 1 {
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }

        let new_ws = open_and_hello("arena");
        let mut switched = false;
        for _ in 0..40 {
            let status = server.state().status_response();
            if status.sessions.len() == 1 && status.sessions[0].place.as_deref() == Some("arena") {
                switched = true;
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        assert!(switched, "expected new socket to take over session");

        drop(old_ws);
        thread::sleep(Duration::from_millis(100));
        let after_old_close = server.state().status_response();
        assert_eq!(after_old_close.sessions.len(), 1);
        assert_eq!(after_old_close.sessions[0].place.as_deref(), Some("arena"));

        drop(new_ws);
        let mut final_removed = false;
        for _ in 0..40 {
            if server.state().status_response().sessions.is_empty() {
                final_removed = true;
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        assert!(final_removed, "closing new socket must remove session");

        let lock_path = dir.join(".rogrid").join(constants::COMPANION_LOCKFILE_NAME);
        assert!(lock_path.is_file());
        server.shutdown();
        assert!(!lock_path.exists());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
