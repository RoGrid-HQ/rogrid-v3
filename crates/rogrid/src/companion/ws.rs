use std::sync::Arc;
use std::time::Duration;

use axum::extract::ws::{Message, WebSocket};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;

use super::state::{CompanionState, OutboundCommand, SessionReject, StudioSession};
use super::telemetry::{self, Batch, Open};
use super::wait_for_shutdown;
use crate::constants;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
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
    build: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum WsClientMessage {
    Hello(StudioHelloPayload),
    Identity(StudioHelloPayload),
    Ping,
    LiveOpen(Open),
    LiveBatch(Batch),
}

fn rejected_frame(reason: &str, retryable: bool) -> Message {
    Message::Text(
        json!({
            "type": "rejected",
            "message": reason,
            "retryable": retryable,
        })
        .to_string()
        .into(),
    )
}

fn status_frame(state: &CompanionState, instance_id: &str, kind: &str) -> Message {
    let (server, place) = state.session_status(instance_id);
    let mut payload = json!({ "type": kind, "server": server });
    if kind == "accepted" {
        payload["protocolVersion"] = json!(constants::COMPANION_PROTOCOL_VERSION);
    }
    if let Some(place) = place {
        payload["resolvedPlace"] = Value::String(place);
    }
    Message::Text(payload.to_string().into())
}

fn validate_session_field(label: &str, value: &str) -> Result<(), SessionReject> {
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
    if payload
        .build
        .as_deref()
        .is_some_and(|b| !telemetry::valid_build(b))
    {
        return Err(SessionReject {
            reason: "Invalid build stamp.".into(),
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

pub(super) async fn handle_studio_websocket(
    socket: WebSocket,
    state: Arc<CompanionState>,
    mut shutdown_rx: watch::Receiver<bool>,
) {
    let (mut ws_tx, mut ws_rx) = socket.split();
    let conn_id = state.next_connection_id();
    let (outbound_tx, mut outbound_rx) = mpsc::unbounded_channel::<OutboundCommand>();
    let mut status_rx = state.subscribe_status();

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

    let register = |payload: StudioHelloPayload, identity: bool| {
        validate_hello_payload(&payload)?;
        state.register_session(
            conn_id,
            outbound_tx.clone(),
            payload.protocol_version,
            StudioSession {
                instance_id: payload.instance_id,
                build: payload.build,
                mode: payload.mode,
                project: payload.project,
                place: payload.place,
                place_id: payload.place_id,
                game_id: payload.game_id,
                transport: "websocket".into(),
                connected_at_ms: 0,
                last_seen_ms: 0,
            },
            identity,
        )
    };
    let mode = hello_payload.mode.clone();
    let registered_id = hello_payload.instance_id.clone();
    if let Err(reject) = register(hello_payload, false) {
        let _ = ws_tx
            .send(rejected_frame(&reject.reason, reject.retryable))
            .await;
        let _ = ws_tx.send(Message::Close(None)).await;
        return;
    }

    if ws_tx
        .send(status_frame(&state, &registered_id, "accepted"))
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
                    Some(OutboundCommand::Reject { reason, retryable }) => {
                        let _ = ws_tx.send(rejected_frame(&reason, retryable)).await;
                        break;
                    }
                    Some(OutboundCommand::Close) | None => break,
                }
            }
            update = status_rx.recv() => {
                match update {
                    Ok(()) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        let msg = status_frame(&state, &registered_id, "compile_status");
                        if ws_tx.send(msg).await.is_err() {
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
                        match telemetry::decode_live::<WsClientMessage>(text.as_bytes()) {
                            Ok(WsClientMessage::Hello(_)) => {
                                let _ = ws_tx.send(rejected_frame("Only one hello is allowed.", false)).await;
                                break;
                            }
                            Ok(WsClientMessage::Identity(payload)) => {
                                if registered_id != payload.instance_id || mode != payload.mode {
                                    let _ = ws_tx.send(rejected_frame("Studio identity changed.", false)).await;
                                    break;
                                }
                                if let Err(reject) = register(payload, true) {
                                    let _ = ws_tx
                                        .send(rejected_frame(&reject.reason, reject.retryable))
                                        .await;
                                    break;
                                }
                                if ws_tx
                                    .send(status_frame(&state, &registered_id, "accepted"))
                                    .await
                                    .is_err()
                                {
                                    break;
                                }
                            }
                            Ok(message @ (WsClientMessage::LiveOpen(_) | WsClientMessage::LiveBatch(_))) => {
                                let result = match message {
                                    WsClientMessage::LiveOpen(open) => state.live_open(&registered_id, conn_id, open),
                                    WsClientMessage::LiveBatch(batch) => state.live_batch(&registered_id, conn_id, batch),
                                    _ => unreachable!(),
                                };
                                let reply = match result {
                                    Ok(ack) => json!(ack),
                                    Err(reason) => json!({"type":"error","message":reason,"retryable":true}),
                                };
                                if ws_tx.send(Message::Text(reply.to_string().into())).await.is_err() {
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
#[path = "../../tests/support/ws_frames.rs"]
mod frames;
#[cfg(test)]
mod tests {
    use std::io::{self, Read, Write};
    use std::net::TcpStream;
    use std::path::PathBuf;
    use std::thread;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    use serde_json::json;

    use crate::companion::CompanionServer;
    use crate::constants;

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

    use super::frames;
    use frames::{build_masked_text_frame, read_status_frame};

    // Timed socket reads can be interrupted when a parallel test reaps a child.
    fn read_reply(stream: &mut TcpStream, buf: &mut [u8]) -> usize {
        loop {
            match stream.read(buf) {
                Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                result => return result.unwrap(),
            }
        }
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
            let n = read_reply(&mut s, &mut b);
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
        let n = read_reply(&mut ws_client, &mut resp_buf);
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
        let n = read_reply(&mut ws_client, &mut resp_buf);
        assert!(String::from_utf8_lossy(&resp_buf[..n]).contains("\"type\":\"pong\""));

        ws_client
            .write_all(&build_masked_text_frame(&hello))
            .unwrap();
        assert_eq!(read_status_frame(&mut ws_client)["type"], "rejected");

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
        let n = read_reply(&mut bad_ws, &mut resp_buf);
        let bad_reply = String::from_utf8_lossy(&resp_buf[..n]);
        assert!(
            bad_reply.contains("\"type\":\"rejected\"")
                && bad_reply.contains("\"message\":")
                && !bad_reply.contains("\"reason\":")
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
