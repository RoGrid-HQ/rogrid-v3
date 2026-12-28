use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

use rogrid::companion::CompanionServer;
use rogrid::companion::state::{ActiveSync, SyncInfo};
use rogrid::compiler::{CompileOptions, EmitMode, compile};
use rogrid::config::SyncTool;
use rogrid::constants;
use rogrid::mcp;

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("rogrid-int-{label}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn write_file(base: &Path, rel: &str, contents: &str) {
    let path = base.join(rel);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, contents).unwrap();
}

fn build_masked_text_frame(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mask = [0x37, 0xfa, 0x21, 0x3d];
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

fn open_ws(port: u16) -> TcpStream {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let handshake = format!(
        "GET /v1/ws HTTP/1.1\r\n\
         Host: 127.0.0.1:{port}\r\n\
         Upgrade: websocket\r\n\
         Connection: Upgrade\r\n\
         Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
         Sec-WebSocket-Version: 13\r\n\r\n"
    );
    stream.write_all(handshake.as_bytes()).unwrap();
    let mut buf = [0u8; 512];
    let n = stream.read(&mut buf).unwrap();
    let resp = String::from_utf8_lossy(&buf[..n]);
    assert!(
        resp.contains("101 Switching Protocols"),
        "handshake failed: {resp}"
    );
    stream
}

fn read_status_frame(stream: &mut TcpStream) -> Value {
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut header = [0; 2];
    stream.read_exact(&mut header).unwrap();
    assert_eq!(header[0], 0x81);
    let length = match header[1] {
        126 => {
            let mut size = [0; 2];
            stream.read_exact(&mut size).unwrap();
            u16::from_be_bytes(size) as usize
        }
        short @ 0..=125 => short as usize,
        _ => panic!("unexpected status frame size"),
    };
    let mut payload = vec![0; length];
    stream.read_exact(&mut payload).unwrap();
    serde_json::from_slice(&payload).unwrap()
}

#[test]
fn single_place_sync_is_live_in_studio_and_mcp_and_clears_on_exit() {
    let dir = TempDir::new("single-sync");
    write_file(
        dir.path(),
        "rogrid.toml",
        "[project]\nname='Game'\n[dev]\nsync='rojo'",
    );
    let config = rogrid::config::load(dir.path()).unwrap();
    let server = CompanionServer::start(dir.path(), &config, 0).unwrap();
    let status = || {
        let response = mcp::handle_request_json(dir.path(),
            r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"rogrid_status","arguments":{}}}"#).unwrap();
        response["result"]["structuredContent"].clone()
    };
    assert!(status().get("sync").is_none());
    let sync = SyncInfo {
        tool: SyncTool::Argon,
        port: constants::DEFAULT_ARGON_PORT,
    };
    server.state().update_sync(ActiveSync::from([(None, sync)]));
    let expected = json!({"tool":"argon", "port": constants::DEFAULT_ARGON_PORT});
    assert_eq!(status()["sync"], expected);
    let mut studio = open_ws(server.port());
    studio
        .write_all(&build_masked_text_frame(
            &json!({
                "type":"hello", "protocolVersion":constants::COMPANION_PROTOCOL_VERSION,
                "instanceId":"single", "mode":"edit", "placeId":0,
            })
            .to_string(),
        ))
        .unwrap();
    let accepted = read_status_frame(&mut studio);
    assert_eq!(accepted["server"]["sync"], expected);
    server.state().update_sync(ActiveSync::new());
    let update = read_status_frame(&mut studio);
    assert_eq!(update["type"], "compile_status");
    assert_eq!(update["server"]["revision"], accepted["server"]["revision"]);
    assert!(update["server"].get("sync").is_none());
    assert!(status().get("sync").is_none());
}

#[test]
fn dev_mode_emits_place_metadata_and_release_strips_it() {
    let dir = TempDir::new("dev-vs-release");
    write_file(
        dir.path(),
        "rogrid.toml",
        r#"
[project]
name = "sky-clash"

[places.lobby]
groups = []

[places.arena]
groups = []
"#,
    );
    write_file(dir.path(), "src/server/Core.luau", "--!strict\nreturn {}\n");
    write_file(
        dir.path(),
        "places/lobby/server/Lobby.luau",
        "--!strict\nreturn {}\n",
    );
    write_file(
        dir.path(),
        "places/arena/server/Arena.luau",
        "--!strict\nreturn {}\n",
    );

    let dev_out = compile(&CompileOptions {
        root_dir: dir.path().to_path_buf(),
        out_dir: Some(dir.path().to_path_buf()),
        emit_mode: EmitMode::Dev,
    })
    .unwrap();
    assert!(
        !dev_out.diagnostics.has_errors(),
        "unexpected diagnostics: {:?}",
        dev_out.diagnostics.items()
    );

    let lobby_meta_path = dir
        .path()
        .join(".rogrid/places/lobby/out/ReplicatedStorage/RoGrid")
        .join(constants::ROJO_META_FILE_NAME);
    let arena_meta_path = dir
        .path()
        .join(".rogrid/places/arena/out/ReplicatedStorage/RoGrid")
        .join(constants::ROJO_META_FILE_NAME);

    let lobby_meta: Value =
        serde_json::from_str(&fs::read_to_string(&lobby_meta_path).unwrap()).unwrap();
    let arena_meta: Value =
        serde_json::from_str(&fs::read_to_string(&arena_meta_path).unwrap()).unwrap();

    assert_eq!(
        lobby_meta["properties"]["Attributes"][constants::ATTR_ROGRID_PROJECT]["String"],
        "sky-clash"
    );
    assert_eq!(
        lobby_meta["properties"]["Attributes"][constants::ATTR_ROGRID_PLACE]["String"],
        "lobby"
    );
    assert_eq!(
        arena_meta["properties"]["Attributes"][constants::ATTR_ROGRID_PLACE]["String"],
        "arena"
    );

    // Release build strips dev metadata cleanly.
    let rel_out = compile(&CompileOptions {
        root_dir: dir.path().to_path_buf(),
        out_dir: Some(dir.path().to_path_buf()),
        emit_mode: EmitMode::Release,
    })
    .unwrap();
    assert!(!rel_out.diagnostics.has_errors());
    assert!(!lobby_meta_path.exists());
    assert!(!arena_meta_path.exists());
}

#[test]
fn companion_hub_multiplace_websockets_and_mcp_end_to_end() {
    let dir = TempDir::new("e2e-multiplace-mcp");
    write_file(
        dir.path(),
        "rogrid.toml",
        r#"
[project]
name = "battle-royale"

[places.lobby]
place_ids = [1001]
groups = ["hud"]

[places.arena]
place_ids = [1002]
groups = ["hud"]
"#,
    );
    write_file(
        dir.path(),
        "groups/hud/server/Banner.luau",
        r#"
--!strict
local State = require("@rogrid/state")
local banner = State.global({ text = "Welcome" })
return { banner = banner }
"#,
    );
    write_file(
        dir.path(),
        "places/lobby/server/Queue.luau",
        r#"
--!strict
local Net = require("@rogrid/net")
local Queue = {}
Queue.join = Net.remote(function(player: Player, mode: string): boolean
    return mode ~= ""
end)
return Queue
"#,
    );
    write_file(
        dir.path(),
        "places/arena/server/Combat.luau",
        r#"
--!strict
local Net = require("@rogrid/net")
local Combat = {}
Combat.hit = Net.remote(function(player: Player, targetId: number)
end)
return Combat
"#,
    );

    let compiled = compile(&CompileOptions {
        root_dir: dir.path().to_path_buf(),
        out_dir: Some(dir.path().to_path_buf()),
        emit_mode: EmitMode::Dev,
    })
    .unwrap();
    assert!(
        !compiled.diagnostics.has_errors(),
        "unexpected diagnostics: {:?}",
        compiled.diagnostics.items()
    );

    let mut server = CompanionServer::start(dir.path(), &compiled.project.config, 0).unwrap();
    let mut sync = ActiveSync::from([
        (
            Some("lobby".into()),
            SyncInfo {
                tool: SyncTool::Rojo,
                port: constants::DEFAULT_ROJO_PORT,
            },
        ),
        (
            Some("arena".into()),
            SyncInfo {
                tool: SyncTool::Rojo,
                port: constants::DEFAULT_ROJO_PORT + 2,
            },
        ),
    ]);
    server.state().update_from_compile(&compiled, sync.clone());

    // Rebuild must NOT prune `.rogrid/companion.json`.
    let rebuilt = compile(&CompileOptions {
        root_dir: dir.path().to_path_buf(),
        out_dir: Some(dir.path().to_path_buf()),
        emit_mode: EmitMode::Dev,
    })
    .unwrap();
    assert!(!rebuilt.diagnostics.has_errors());
    assert!(
        dir.path()
            .join(".rogrid")
            .join(constants::COMPANION_LOCKFILE_NAME)
            .is_file()
    );

    // Verify generated Rojo `default.project.json` emits `servePlaceIds` per place.
    let lobby_proj: Value = serde_json::from_str(
        &fs::read_to_string(
            dir.path()
                .join(".rogrid/places/lobby")
                .join(constants::ROJO_PROJECT_FILE_NAME),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(lobby_proj["servePlaceIds"], json!([1001]));

    // Connect two Studio windows simultaneously: lobby (edit) and arena (play_server).
    // Arena sends no synced project/place attributes to verify `placeId` auto-tags it as `arena`.
    let mut lobby_ws = open_ws(server.port());
    lobby_ws
        .write_all(&build_masked_text_frame(
            &json!({
                "type": "hello",
                "protocolVersion": constants::COMPANION_PROTOCOL_VERSION,
                "instanceId": "studio-lobby",
                "mode": "edit",
                "project": "battle-royale",
                "place": "lobby",
                "placeId": 1001,
                "gameId": 42
            })
            .to_string(),
        ))
        .unwrap();

    let mut arena_ws = open_ws(server.port());
    arena_ws
        .write_all(&build_masked_text_frame(
            &json!({
                "type": "hello",
                "protocolVersion": constants::COMPANION_PROTOCOL_VERSION,
                "instanceId": "studio-arena",
                "mode": "play_server",
                "placeId": 1002,
                "gameId": 42
            })
            .to_string(),
        ))
        .unwrap();

    let lobby_info = json!({"tool":"rojo","port":constants::DEFAULT_ROJO_PORT});
    let arena_info = json!({"tool":"rojo","port":constants::DEFAULT_ROJO_PORT + 2});
    assert_eq!(
        read_status_frame(&mut lobby_ws)["server"]["sync"],
        lobby_info
    );
    assert_eq!(
        read_status_frame(&mut arena_ws)["server"]["sync"],
        arena_info
    );

    // Reject a Studio window with wrong protocolVersion, wrong project, or unlisted placeId.
    for bad_hello in [
        json!({
            "type": "hello",
            "protocolVersion": 999,
            "instanceId": "bad-ver",
            "mode": "edit",
            "placeId": 1001
        }),
        json!({
            "type": "hello",
            "protocolVersion": constants::COMPANION_PROTOCOL_VERSION,
            "instanceId": "bad-proj",
            "mode": "edit",
            "project": "other-game",
            "placeId": 0
        }),
        json!({
            "type": "hello",
            "protocolVersion": constants::COMPANION_PROTOCOL_VERSION,
            "instanceId": "bad-place-id",
            "mode": "edit",
            "placeId": 999999
        }),
    ] {
        let mut bad_ws = open_ws(server.port());
        bad_ws
            .write_all(&build_masked_text_frame(&bad_hello.to_string()))
            .unwrap();
        let _ = bad_ws.set_read_timeout(Some(Duration::from_secs(2)));
        let mut buf = [0u8; 2048];
        let mut received = String::new();
        for _ in 0..4 {
            match bad_ws.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    received.push_str(&String::from_utf8_lossy(&buf[..n]));
                    if received.contains("\"type\":\"rejected\"") {
                        break;
                    }
                }
            }
        }
        assert!(
            received.contains("\"type\":\"rejected\"") && received.contains("\"retryable\":false"),
            "expected permanent rejected frame for {bad_hello}, got: {received}"
        );
    }

    // Wait for both WebSocket sessions to register.
    let mut both_connected = false;
    for _ in 0..50 {
        if server.state().status_response().sessions.len() == 2 {
            both_connected = true;
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }
    assert!(
        both_connected,
        "expected both lobby and arena Studio sessions"
    );

    // MCP `rogrid_status` sees both connected Studio sessions live.
    let status_resp = mcp::handle_request_json(
        dir.path(),
        r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"rogrid_status","arguments":{}}}"#,
    )
    .unwrap();
    let status_body = &status_resp["result"]["structuredContent"];
    assert_eq!(status_body["running"], true);
    assert_eq!(status_body["project"], "battle-royale");
    assert_eq!(status_body["compile"]["status"], "ok");
    assert_eq!(status_body["sessions"].as_array().unwrap().len(), 2);
    assert!(status_body.get("sync").is_none());
    assert_eq!(status_body["places"][0]["sync"], arena_info);
    assert_eq!(status_body["places"][1]["sync"], lobby_info);
    sync.remove(&Some("arena".into()));
    server.state().update_from_compile(&rebuilt, sync);
    assert_eq!(
        read_status_frame(&mut lobby_ws)["server"]["sync"],
        lobby_info
    );
    assert!(
        read_status_frame(&mut arena_ws)["server"]
            .get("sync")
            .is_none()
    );

    // MCP `rogrid_places` groups each connected session under its place.
    let places_resp = mcp::handle_request_json(
        dir.path(),
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"rogrid_places","arguments":{}}}"#,
    )
    .unwrap();
    let places = places_resp["result"]["structuredContent"]["places"]
        .as_array()
        .unwrap();
    assert_eq!(places.len(), 2);
    for place in places {
        assert_eq!(place["connectedSessions"].as_array().unwrap().len(), 1);
    }

    // MCP `rogrid_schema` filters cleanly per place while including shared group states.
    let lobby_schema_resp = mcp::handle_request_json(
        dir.path(),
        r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"rogrid_schema","arguments":{"place":"lobby"}}}"#,
    )
    .unwrap();
    let lobby_schema = &lobby_schema_resp["result"]["structuredContent"];
    assert_eq!(lobby_schema["source"], "live");
    assert_eq!(lobby_schema["endpoints"].as_array().unwrap().len(), 1);
    assert_eq!(lobby_schema["endpoints"][0]["name"], "join");
    assert_eq!(lobby_schema["states"].as_array().unwrap().len(), 1);
    assert_eq!(lobby_schema["states"][0]["name"], "banner");

    // Unknown place returns an MCP error live just like offline.
    let bad_place_resp = mcp::handle_request_json(
        dir.path(),
        r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"rogrid_schema","arguments":{"place":"nonexistent"}}}"#,
    )
    .unwrap();
    assert_eq!(bad_place_resp["result"]["isError"], true);

    // A stale lockfile in another project pointing at this server's port must NOT return
    // `battle-royale`'s schema to that other project (both when `project_root` is missing
    // and when it matches the other project while the live server belongs to `battle-royale`).
    let other_dir = TempDir::new("other-project-stale-lock");
    write_file(
        other_dir.path(),
        "rogrid.toml",
        "[project]\nname = \"other-game\"\n\n[places.other_place]\n",
    );
    write_file(
        other_dir.path(),
        "places/other_place/src/server/Hello.luau",
        "return {}\n",
    );
    let other_root = fs::canonicalize(other_dir.path())
        .unwrap_or_else(|_| other_dir.path().to_path_buf())
        .to_string_lossy()
        .into_owned();
    for lock_payload in [
        json!({
            "protocol_version": constants::COMPANION_PROTOCOL_VERSION,
            "port": server.port(),
            "pid": 999999,
            "project": "other-game",
            "places": ["other_place"]
        }),
        json!({
            "protocol_version": constants::COMPANION_PROTOCOL_VERSION,
            "port": server.port(),
            "pid": 999999,
            "project": "other-game",
            "project_root": other_root,
            "places": ["other_place"]
        }),
    ] {
        write_file(
            other_dir.path(),
            ".rogrid/companion.json",
            &lock_payload.to_string(),
        );
        for req in [
            r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"rogrid_schema","arguments":{}}}"#,
            r#"{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"rogrid_schema","arguments":{"place":"other_place"}}}"#,
        ] {
            let other_schema = mcp::handle_request_json(other_dir.path(), req).unwrap();
            assert_eq!(other_schema["result"]["isError"], false, "{other_schema}");
            assert_eq!(
                other_schema["result"]["structuredContent"]["source"],
                "static"
            );
            assert_eq!(
                other_schema["result"]["structuredContent"]["project"],
                "other-game"
            );
        }
    }

    drop(lobby_ws);
    drop(arena_ws);
    server.shutdown();
}

#[test]
fn companion_hardening_rejects_origins_bad_fields_duplicate_sockets_and_slow_shutdown() {
    let dir = TempDir::new("companion-hardening");
    write_file(
        dir.path(),
        "rogrid.toml",
        "[project]\nname = \"single-game\"\n",
    );
    let cfg = rogrid::config::load(dir.path()).unwrap();
    let mut server = CompanionServer::start(dir.path(), &cfg, 0).unwrap();
    let port = server.port();

    // 1. Any browser `Origin` (including localhost on another port) is rejected with 403.
    let mut origin_req = TcpStream::connect(("127.0.0.1", port)).unwrap();
    origin_req
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    origin_req
        .write_all(
            format!(
                "GET /v1/status HTTP/1.1\r\n\
                 Host: 127.0.0.1:{port}\r\n\
                 Origin: http://localhost:3000\r\n\
                 Connection: close\r\n\r\n"
            )
            .as_bytes(),
        )
        .unwrap();
    let mut buf = [0u8; 512];
    let n = origin_req.read(&mut buf).unwrap();
    assert!(
        String::from_utf8_lossy(&buf[..n]).contains("403 Forbidden"),
        "expected 403 for localhost Origin, got: {}",
        String::from_utf8_lossy(&buf[..n])
    );

    // 2. Invalid mode, oversized instanceId, control chars, and place on single-place project are rejected.
    let oversized_id = "x".repeat(constants::COMPANION_MAX_SESSION_FIELD_BYTES + 10);
    for bad_hello in [
        json!({
            "type": "hello",
            "protocolVersion": constants::COMPANION_PROTOCOL_VERSION,
            "instanceId": "bad-mode",
            "mode": "arbitrary-text"
        }),
        json!({
            "type": "hello",
            "protocolVersion": constants::COMPANION_PROTOCOL_VERSION,
            "instanceId": oversized_id,
            "mode": "edit"
        }),
        json!({
            "type": "hello",
            "protocolVersion": constants::COMPANION_PROTOCOL_VERSION,
            "instanceId": "bad\nctrl",
            "mode": "edit"
        }),
        json!({
            "type": "hello",
            "protocolVersion": constants::COMPANION_PROTOCOL_VERSION,
            "instanceId": "single-with-place",
            "mode": "edit",
            "place": "lobby"
        }),
    ] {
        let mut ws = open_ws(port);
        ws.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        ws.write_all(&build_masked_text_frame(&bad_hello.to_string()))
            .unwrap();
        let n = ws.read(&mut buf).unwrap();
        let reply = String::from_utf8_lossy(&buf[..n]);
        assert!(
            reply.contains("\"type\":\"rejected\"") && reply.contains("\"retryable\":false"),
            "expected permanent rejection for {bad_hello}, got: {reply}"
        );
    }

    // 3. Reusing an `instanceId` closes the previous socket instead of leaking it open.
    let mut first_ws = open_ws(port);
    first_ws
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let hello_same = json!({
        "type": "hello",
        "protocolVersion": constants::COMPANION_PROTOCOL_VERSION,
        "instanceId": "dup-studio",
        "mode": "edit"
    })
    .to_string();
    first_ws
        .write_all(&build_masked_text_frame(&hello_same))
        .unwrap();
    let _ = first_ws.read(&mut buf).unwrap();

    let mut second_ws = open_ws(port);
    second_ws
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    second_ws
        .write_all(&build_masked_text_frame(&hello_same))
        .unwrap();
    let _ = second_ws.read(&mut buf).unwrap();

    // First socket should receive Close / EOF promptly.
    let mut closed_old = false;
    for _ in 0..4 {
        match first_ws.read(&mut buf) {
            Ok(0) => {
                closed_old = true;
                break;
            }
            Ok(n) if buf[..n].contains(&0x88) => {
                closed_old = true;
                break;
            }
            Ok(_) => continue,
            Err(_) => break,
        }
    }
    assert!(
        closed_old,
        "expected superseded socket to be closed by server"
    );
    drop(second_ws);

    // 4. A half-sent HTTP request must NOT block `shutdown()` or leave `companion.json` behind.
    let mut slow_client = TcpStream::connect(("127.0.0.1", port)).unwrap();
    slow_client.write_all(b"GET /v1/ping HTTP/1.1\r\n").unwrap();
    let start = std::time::Instant::now();
    server.shutdown();
    let elapsed = start.elapsed();
    assert!(
        elapsed < Duration::from_secs(constants::COMPANION_SHUTDOWN_TIMEOUT_SECS + 3),
        "shutdown hung for {elapsed:?} with a half-open HTTP request"
    );
    assert!(
        !dir.path()
            .join(".rogrid")
            .join(constants::COMPANION_LOCKFILE_NAME)
            .exists(),
        "companion.json must be removed on shutdown even with slow clients"
    );
    drop(slow_client);
}

#[cfg(unix)]
#[test]
fn companion_lockfile_refuses_symlinks() {
    use std::os::unix::fs::symlink;

    let dir = TempDir::new("companion-lockfile-symlink");
    write_file(
        dir.path(),
        "rogrid.toml",
        "[project]\nname = \"sym-game\"\n",
    );
    let victim = dir.path().join("outside.txt");
    write_file(dir.path(), "outside.txt", "untouched");

    let rogrid_dir = dir.path().join(".rogrid");
    fs::create_dir_all(&rogrid_dir).unwrap();
    symlink(&victim, rogrid_dir.join(constants::COMPANION_LOCKFILE_NAME)).unwrap();

    let cfg = rogrid::config::load(dir.path()).unwrap();
    let err = CompanionServer::start(dir.path(), &cfg, 0);
    assert!(
        err.is_err(),
        "expected companion start to refuse symlinked lockfile"
    );
    assert_eq!(fs::read_to_string(&victim).unwrap(), "untouched");
}

#[test]
fn adding_place_ids_matches_an_already_connected_studio_window() {
    let dir = TempDir::new("live-place-ids");
    let original = "[project]\nname='Game'\n[places.lobby]\n[places.arena]";
    let cfg = rogrid::config::parse_str(original).unwrap();
    let server = CompanionServer::start(dir.path(), &cfg, 0).unwrap();
    let mut studio = open_ws(server.port());
    studio
        .write_all(&build_masked_text_frame(
            &json!({
                "type":"hello", "protocolVersion":constants::COMPANION_PROTOCOL_VERSION,
                "instanceId":"lobby", "mode":"edit", "placeId":123,
            })
            .to_string(),
        ))
        .unwrap();
    let accepted = read_status_frame(&mut studio);
    assert!(accepted.get("resolvedPlace").is_none());
    assert!(accepted["server"].get("sync").is_none());

    write_file(dir.path(), "places/lobby/server/main.luau", "");
    write_file(dir.path(), "places/arena/server/main.luau", "");
    let lobby = SyncInfo {
        tool: SyncTool::Rojo,
        port: constants::DEFAULT_ROJO_PORT,
    };
    let arena = SyncInfo {
        port: lobby.port + 2,
        ..lobby
    };
    let mut rebuild = |config: &str, sync: ActiveSync| {
        write_file(dir.path(), "rogrid.toml", config);
        let compiled = compile(&CompileOptions {
            root_dir: dir.path().to_path_buf(),
            out_dir: Some(dir.path().to_path_buf()),
            emit_mode: EmitMode::Dev,
        })
        .unwrap();
        assert!(!compiled.diagnostics.has_errors());
        server.state().update_from_compile(&compiled, sync);
        let update = read_status_frame(&mut studio);
        assert_eq!(update["type"], "compile_status", "{update}");
        let status = server.state().status_response();
        assert_eq!(status.sessions.len(), 1);
        assert_eq!(json!(status.sessions[0].place), update["resolvedPlace"]);
        update
    };

    let added = rebuild(
        &format!("{original}\nplace_ids=[123]"),
        ActiveSync::from([(Some("arena".into()), arena)]),
    );
    assert_eq!(added["resolvedPlace"], "arena");
    assert_eq!(added["server"]["sync"], json!(arena));

    let moved = original.replace("[places.lobby]", "[places.lobby]\nplace_ids=[123]");
    let lobby_sync = ActiveSync::from([(Some("lobby".into()), lobby)]);
    let updated = rebuild(&moved, lobby_sync.clone());
    assert_eq!(updated["resolvedPlace"], "lobby");
    assert_eq!(updated["server"]["sync"], json!(lobby));

    let renamed = rebuild(&moved.replace("Game", "Renamed"), lobby_sync.clone());
    assert_eq!(renamed["server"]["project"], "Renamed");
    assert_eq!(renamed["resolvedPlace"], "lobby");
    assert_eq!(renamed["server"]["sync"], json!(lobby));
    assert_eq!(
        server.state().status_response().sessions[0]
            .project
            .as_deref(),
        Some("Renamed")
    );

    // Even if lobby is still being served via --place, the window is unmatched.
    let removed = rebuild(&original.replace("Game", "Renamed"), lobby_sync);
    assert!(removed.get("resolvedPlace").is_none());
    assert!(removed["server"].get("sync").is_none());
    assert!(
        server.state().status_response().sessions[0]
            .project
            .is_none()
    );

    // A subsequent Studio sync reports the actual attributes on the same connection.
    studio
        .write_all(&build_masked_text_frame(
            &json!({
                "type":"identity", "protocolVersion":constants::COMPANION_PROTOCOL_VERSION,
                "instanceId":"lobby", "mode":"edit", "placeId":123,
                "project":"Renamed", "place":"lobby",
            })
            .to_string(),
        ))
        .unwrap();
    let synced = read_status_frame(&mut studio);
    assert_eq!(synced["type"], "accepted");
    assert_eq!(synced["resolvedPlace"], "lobby");
    assert_eq!(synced["server"]["sync"], json!(lobby));
}
