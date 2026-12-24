pub mod crypto;
pub mod http;
pub mod lockfile;
pub mod state;
pub mod ws;

use std::fmt;
use std::io;
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use serde::Deserialize;
use serde_json::json;

use crate::config::ProjectConfig;
use crate::constants;
use lockfile::CompanionLockfile;
use state::{CompanionState, StudioSession};
use ws::{WebSocketConn, WsEvent};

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

pub struct CompanionServer {
    port: u16,
    project_root: PathBuf,
    lockfile_path: PathBuf,
    lockfile: CompanionLockfile,
    state: Arc<CompanionState>,
    shutdown: Arc<AtomicBool>,
    accept_thread: Option<JoinHandle<()>>,
}

impl CompanionServer {
    pub fn start(
        project_root: &Path,
        config: &ProjectConfig,
        requested_port: u16,
    ) -> Result<Self, CompanionStartError> {
        let addr = SocketAddr::from(([127, 0, 0, 1], requested_port));
        let listener = TcpListener::bind(addr).map_err(|err| {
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
        listener.set_nonblocking(true).map_err(|err| {
            CompanionStartError::Other(format!("failed to configure companion listener: {err}"))
        })?;

        let actual_port = listener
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
        lockfile.write_to(&lockfile_path).map_err(|err| {
            CompanionStartError::Other(format!(
                "failed to write `{}`: {err}",
                lockfile_path.display()
            ))
        })?;

        let shutdown = Arc::new(AtomicBool::new(false));
        let active_conns = Arc::new(AtomicUsize::new(0));

        let t_state = Arc::clone(&state);
        let t_shutdown = Arc::clone(&shutdown);
        let t_conns = Arc::clone(&active_conns);

        let accept_thread = thread::spawn(move || {
            accept_loop(listener, actual_port, t_state, t_shutdown, t_conns);
        });

        Ok(Self {
            port: actual_port,
            project_root: project_root.to_path_buf(),
            lockfile_path,
            lockfile,
            state,
            shutdown,
            accept_thread: Some(accept_thread),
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
        if updated.write_to(&new_path).is_ok() {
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
        self.shutdown.store(true, Ordering::SeqCst);
        if let Some(handle) = self.accept_thread.take() {
            let _ = handle.join();
        }
        self.lockfile.remove_if_owned(&self.lockfile_path);
    }
}

impl Drop for CompanionServer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

struct ConnGuard(Arc<AtomicUsize>);

impl Drop for ConnGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

fn try_acquire(counter: &AtomicUsize, limit: usize) -> bool {
    let mut cur = counter.load(Ordering::Acquire);
    loop {
        if cur >= limit {
            return false;
        }
        match counter.compare_exchange_weak(cur, cur + 1, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => return true,
            Err(next) => cur = next,
        }
    }
}

fn accept_loop(
    listener: TcpListener,
    port: u16,
    state: Arc<CompanionState>,
    shutdown: Arc<AtomicBool>,
    active_conns: Arc<AtomicUsize>,
) {
    while !shutdown.load(Ordering::Acquire) {
        match listener.accept() {
            Ok((mut stream, _)) => {
                let _ = stream.set_nonblocking(false);
                if !try_acquire(&active_conns, constants::COMPANION_MAX_CONNECTIONS) {
                    http::write_error(
                        &mut stream,
                        503,
                        "Service Unavailable",
                        "companion server is busy",
                    );
                    continue;
                }

                let guard = ConnGuard(Arc::clone(&active_conns));
                let state = Arc::clone(&state);
                let shutdown = Arc::clone(&shutdown);
                thread::spawn(move || {
                    let _guard = guard;
                    handle_connection(stream, port, &state, &shutdown);
                });
            }
            Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(constants::COMPANION_ACCEPT_POLL_MS));
            }
            Err(_) => {
                thread::sleep(Duration::from_millis(
                    constants::COMPANION_ACCEPT_ERR_BACKOFF_MS,
                ));
            }
        }
    }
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

fn handle_connection(
    stream: TcpStream,
    port: u16,
    state: &Arc<CompanionState>,
    shutdown: &Arc<AtomicBool>,
) {
    let Ok(mut err_stream) = stream.try_clone() else {
        return;
    };

    let (req, mut reader) = match http::read_request(stream) {
        Ok(parsed) => parsed,
        Err(http::HttpParseError::PayloadTooLarge) => {
            http::write_error(
                &mut err_stream,
                413,
                "Payload Too Large",
                "request body too large",
            );
            return;
        }
        Err(http::HttpParseError::HeadersTooLarge) => {
            http::write_error(
                &mut err_stream,
                431,
                "Request Header Fields Too Large",
                "request headers too large",
            );
            return;
        }
        Err(http::HttpParseError::BadRequest(msg)) => {
            http::write_error(&mut err_stream, 400, "Bad Request", msg);
            return;
        }
        Err(http::HttpParseError::Io(_)) => return,
    };
    drop(err_stream);

    match req.header("host") {
        Some(host) if http::is_allowed_loopback_host(host, port) => {}
        _ => {
            http::write_error(reader.get_mut(), 403, "Forbidden", "invalid Host header");
            return;
        }
    }

    if http::has_disallowed_browser_origin(&req) {
        http::write_error(reader.get_mut(), 403, "Forbidden", "disallowed Origin");
        return;
    }

    match (req.method.as_str(), req.path.as_str()) {
        ("GET", path) if path == constants::COMPANION_WS_PATH => {
            if !req.is_websocket_upgrade() {
                http::write_error(
                    reader.get_mut(),
                    426,
                    "Upgrade Required",
                    "WebSocket upgrade required",
                );
                return;
            }
            let Ok(ws) = WebSocketConn::upgrade(reader, &req) else {
                return;
            };
            handle_studio_websocket(ws, state, shutdown);
        }
        ("GET", "/v1/ping") => {
            http::write_json(reader.get_mut(), 200, "OK", &state.ping_response());
        }
        ("GET", "/v1/status") => {
            http::write_json(reader.get_mut(), 200, "OK", &state.status_response());
        }
        ("GET", "/v1/schema") => {
            let place = req
                .query
                .get("place")
                .map(String::as_str)
                .filter(|s| !s.is_empty());
            match state.schema_response(place) {
                Ok(resp) => http::write_json(reader.get_mut(), 200, "OK", &resp),
                Err(msg) => http::write_error(reader.get_mut(), 400, "Bad Request", &msg),
            }
        }
        _ => {
            http::write_error(reader.get_mut(), 404, "Not Found", "unknown route");
        }
    }
}

fn handle_studio_websocket(
    mut ws: WebSocketConn,
    state: &Arc<CompanionState>,
    shutdown: &Arc<AtomicBool>,
) {
    let conn_id = state.next_connection_id();
    let mut registered_id: Option<String> = None;
    let mut last_pushed_rev = state.compile_revision();

    let welcome = json!({
        "type": "welcome",
        "server": state.ping_response(),
    });
    if ws.send_text(&welcome.to_string()).is_err() {
        return;
    }

    while !shutdown.load(Ordering::Acquire) {
        let current_rev = state.compile_revision();
        if current_rev != last_pushed_rev {
            last_pushed_rev = current_rev;
            let update = json!({
                "type": "compile_status",
                "server": state.ping_response(),
            });
            if ws.send_text(&update.to_string()).is_err() {
                break;
            }
        }

        match ws.read_event() {
            Ok(WsEvent::Timeout) => continue,
            Ok(WsEvent::Closed) => break,
            Ok(WsEvent::Text(text)) => {
                if let Ok(msg) = serde_json::from_str::<WsClientMessage>(&text) {
                    match msg {
                        WsClientMessage::Hello(payload) | WsClientMessage::Identity(payload) => {
                            let (resolved_project, resolved_place) = match state
                                .validate_and_resolve_session(
                                    payload.protocol_version,
                                    payload.project.as_deref(),
                                    payload.place.as_deref(),
                                    payload.place_id,
                                ) {
                                Ok(resolved) => resolved,
                                Err(err_msg) => {
                                    let _ = ws.send_text(
                                        &json!({
                                            "type": "error",
                                            "message": err_msg,
                                        })
                                        .to_string(),
                                    );
                                    break;
                                }
                            };
                            if let Some(prev) = &registered_id
                                && prev != &payload.instance_id
                            {
                                state.remove_session(prev, conn_id);
                            }
                            if state.upsert_session(
                                conn_id,
                                StudioSession {
                                    instance_id: payload.instance_id.clone(),
                                    mode: payload.mode,
                                    project: resolved_project,
                                    place: resolved_place,
                                    place_id: payload.place_id,
                                    game_id: payload.game_id,
                                    transport: "websocket".to_string(),
                                    connected_at_ms: 0,
                                    last_seen_ms: 0,
                                },
                            ) {
                                registered_id = Some(payload.instance_id);
                            } else {
                                break;
                            }
                            let ack = json!({
                                "type": "welcome",
                                "server": state.ping_response(),
                            });
                            if ws.send_text(&ack.to_string()).is_err() {
                                break;
                            }
                        }
                        WsClientMessage::Ping => {
                            if ws
                                .send_text(&json!({ "type": "pong" }).to_string())
                                .is_err()
                            {
                                break;
                            }
                        }
                    }
                }
            }
            Err(_) => break,
        }
    }

    if let Some(id) = registered_id {
        state.remove_session(&id, conn_id);
    }
    ws.send_close();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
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

    #[test]
    fn websocket_connect_registers_multiplace_session_and_cleans_up_on_close() {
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

        let mut ws_client = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let handshake = format!(
            "GET /v1/ws HTTP/1.1\r\n\
             Host: 127.0.0.1:{port}\r\n\
             Upgrade: websocket\r\n\
             Connection: Upgrade\r\n\
             Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
             Sec-WebSocket-Version: 13\r\n\r\n"
        );
        ws_client.write_all(handshake.as_bytes()).unwrap();

        let mut buf = [0u8; 1024];
        let n = ws_client.read(&mut buf).unwrap();
        let resp = String::from_utf8_lossy(&buf[..n]);
        assert!(resp.contains("101 Switching Protocols"));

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

        let mask = [0x11, 0x22, 0x33, 0x44];
        let bytes = hello.as_bytes();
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
        ws_client.write_all(&frame).unwrap();

        // Wait briefly for server to process hello frame.
        let mut connected = false;
        for _ in 0..40 {
            let status = server.state().status_response();
            if status.sessions.len() == 1 && status.sessions[0].place.as_deref() == Some("lobby") {
                connected = true;
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        assert!(connected, "expected lobby Studio session to register");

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

        // Reconnect race: an old socket closing after a new socket reuses the same `instanceId`
        // must NOT delete the live new session.
        let open_and_hello = |place: &str| {
            let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
            s.write_all(handshake.as_bytes()).unwrap();
            let mut b = [0u8; 1024];
            let n = s.read(&mut b).unwrap();
            assert!(String::from_utf8_lossy(&b[..n]).contains("101 Switching Protocols"));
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
            let pbytes = payload.as_bytes();
            let mut f = vec![0x81];
            if pbytes.len() < 126 {
                f.push(0x80 | (pbytes.len() as u8));
            } else {
                f.push(0x80 | 126);
                f.extend_from_slice(&(pbytes.len() as u16).to_be_bytes());
            }
            f.extend_from_slice(&mask);
            for (i, byte) in pbytes.iter().enumerate() {
                f.push(byte ^ mask[i % 4]);
            }
            s.write_all(&f).unwrap();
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
        thread::sleep(Duration::from_millis(120));
        let after_old_close = server.state().status_response();
        assert_eq!(
            after_old_close.sessions.len(),
            1,
            "closing old socket must not remove live reconnected session"
        );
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
