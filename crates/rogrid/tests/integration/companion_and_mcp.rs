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

#[path = "../support/ws_frames.rs"]
mod frames;
use frames::{build_masked_text_frame, read_status_frame};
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
        response["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .to_string()
    };
    assert!(status().contains("sync off"));
    let sync = SyncInfo {
        tool: SyncTool::Argon,
        port: constants::DEFAULT_ARGON_PORT,
    };
    server.state().update_sync(ActiveSync::from([(None, sync)]));
    let expected = json!({"tool":"argon", "port": constants::DEFAULT_ARGON_PORT});
    assert!(status().contains(&format!("argon on {}", sync.port)));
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
    assert!(status().contains("sync off"));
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
    let body = status_resp["result"]["content"][0]["text"]
        .as_str()
        .unwrap();
    assert!(
        body.contains("battle-royale: build") && body.contains("ok, 2 places"),
        "{body}"
    );
    for (place, port, counts) in [
        (
            "arena",
            constants::DEFAULT_ROJO_PORT + 2,
            "0 edit, 1 play_server",
        ),
        (
            "lobby",
            constants::DEFAULT_ROJO_PORT,
            "1 edit, 0 play_server",
        ),
    ] {
        assert!(
            body.lines()
                .any(|l| l.starts_with(place) && l.contains(&format!("rojo on {port}, {counts}"))),
            "{body}"
        );
    }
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

    // MCP `rogrid_schema` filters cleanly per place while including shared group states.
    let lobby_schema_resp = mcp::handle_request_json(
        dir.path(),
        r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"rogrid_schema","arguments":{"place":"lobby"}}}"#,
    )
    .unwrap();
    let text = lobby_schema_resp["result"]["content"][0]["text"]
        .as_str()
        .unwrap();
    assert!(
        text.contains("1 remote, 1 state")
            && text.contains(":join(")
            && text.contains(":banner")
            && !text.contains("Combat"),
        "{text}"
    );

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
            let text = other_schema["result"]["content"][0]["text"]
                .as_str()
                .unwrap();
            assert!(
                text.contains("other-game")
                    && text.contains("offline check")
                    && !text.contains("battle-royale"),
                "{text}"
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

    // 2. Invalid mode, blank instanceId, control chars, and place on single-place project are rejected.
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
            "instanceId": "   ",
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

fn tool(dir: &Path, name: &str, args: Value) -> String {
    let call = json!({
        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": {"name": name, "arguments": args}
    });
    let response = mcp::handle_request_json(dir, &call.to_string()).unwrap();
    assert_eq!(response["result"]["isError"], false, "{response}");
    response["result"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn exchange(socket: &mut TcpStream, payload: Value) -> Value {
    socket
        .write_all(&build_masked_text_frame(&payload.to_string()))
        .unwrap();
    loop {
        let reply = read_status_frame(socket);
        if reply["type"] != "compile_status" {
            return reply;
        }
    }
}

#[test]
fn live_play_replay_sources_state_stop_and_freshness() {
    let dir = TempDir::new("live-bridge");
    write_file(dir.path(), "rogrid.toml", "[project]\nname='sky-arena'\n");
    write_file(
        dir.path(),
        "src/server/Shop.luau",
        r#"--!strict
local Net = require("@rogrid/net")
local State = require("@rogrid/state")
local coins = State.player(0)
local buy = Net.remote(function(player: Player, item: string): boolean
    error("no price")
end)
return {coins=coins, buy=buy}
"#,
    );
    write_file(dir.path(), "src/client/Hud.luau", "--!strict\nreturn {}\n");
    let options = CompileOptions {
        root_dir: dir.path().into(),
        out_dir: Some(dir.path().into()),
        emit_mode: EmitMode::Dev,
    };
    let compiled = compile(&options).unwrap();
    assert!(
        !compiled.diagnostics.has_errors(),
        "{:?}",
        compiled.diagnostics
    );
    let build = &compiled.dev.as_ref().unwrap().build;
    assert_eq!(*build, compile(&options).unwrap().dev.unwrap().build);
    let server = CompanionServer::start(dir.path(), &compiled.project.config, 0).unwrap();
    server
        .state()
        .update_from_compile(&compiled, ActiveSync::new());
    let mut ws = open_ws(server.port());
    let hello = json!({"type":"hello","mode":"play_server","project":"sky-arena","instanceId":"play","protocolVersion":constants::COMPANION_PROTOCOL_VERSION});
    assert_eq!(exchange(&mut ws, hello.clone())["type"], "accepted");
    assert!(tool(dir.path(), "rogrid_state", json!({})).contains("Waiting for the dev recorder"));
    let guid = "d970fd91-05e8-470c-b4af-c28586f67626";
    let open = json!({"type":"live_open","build":build,"runId":guid,"buildMixed":false});
    assert_eq!(exchange(&mut ws, open.clone())["type"], "live_ready");
    let mut contender = open_ws(server.port());
    let mut other = hello.clone();
    other["instanceId"] = json!("other-play");
    assert_eq!(exchange(&mut contender, other)["type"], "accepted");
    let mut other_open = open.clone();
    other_open["runId"] = json!("e970fd91-05e8-470c-b4af-c28586f67626");
    for _ in 0..2 {
        assert_eq!(
            exchange(&mut contender, other_open.clone())["type"],
            "live_conflict"
        );
        assert_eq!(server.state().status_response().conflicting_owners, 1);
        assert!(
            tool(dir.path(), "rogrid_status", json!({})).contains("Conflicting Play servers: 1")
        );
    }
    for _ in 0..100 {
        assert_eq!(
            exchange(&mut contender, json!({"type":"ping"}))["type"],
            "pong"
        );
    }
    let sam = json!({"id":-1,"name":"007Bond"});
    let store = "@state/server/Shop:coins";
    let batch = |seq: u64, records: Value, terminal: bool| {
        json!({
            "type":"live_batch","seq":seq,"atMs":seq*100,"runId":guid,"build":build,"players":[sam],"playersPartial":false,"final":terminal,
            "dropped":{"normal":0,"state":0,"problems":0,"logs":0},"records":records
        })
    };
    let row = json!({"kind":"row","wire":store,"atMs":50,"snapshot":1,"key":{"kind":"player","player":sam},"op":"put","value":250,"grants":[],"viewersPartial":false});
    let initial = batch(
        1,
        json!([
            {"kind":"snapshot_begin","atMs":0,"snapshot":1},
            {"kind":"store","atMs":0,"snapshot":1,"wire":store,"storeKind":"player","public":false,"ready":true,"partial":false,"rowCount":1},
            row,{"kind":"snapshot_end","atMs":50,"snapshot":1,"partial":false}
        ]),
        false,
    );
    let ack = exchange(&mut ws, initial.clone());
    assert_eq!(ack["throughSeq"], 1, "{ack}");
    assert_eq!(ack["needSnapshot"], false);
    // A localhost burst may contain many repeated batches during reconnect.
    for _ in 0..128 {
        assert_eq!(exchange(&mut ws, initial.clone()), ack);
    }
    let mut change = row.clone();
    change.as_object_mut().unwrap().remove("snapshot");
    change["value"] = json!(240);
    let event = json!({"kind":"remote","wire":"@net/server/Shop:buy","atMs":150,"call":"request","actor":sam,"direction":"client_to_server","unreliable":false,"args":[{"name":"item","value":"IronSword"}],"checks":"none","validation":"passed","outcome":"handler_error","reason":"no price","count":1,"stack":[{"source":"ServerScriptService.RoGrid.Shop","line":6}]});
    let client = json!({"kind":"log","side":"client","player":sam,"atMs":160,"level":"error","message":"Players.007Bond.PlayerScripts.RoGrid.Hud:2: no price"});
    let ack = exchange(&mut ws, batch(2, json!([change, client, event]), false));
    assert_eq!(ack["throughSeq"], 2, "{ack}");
    let problems = tool(dir.path(), "rogrid_activity", json!({}));
    assert!(
        problems.contains("1 problem,")
            && problems.contains("src/server/Shop.luau:6")
            && problems.contains("IronSword"),
        "{problems}"
    );
    let id = server.state().status_response().live[0].newest_id.unwrap();
    let detail = tool(dir.path(), "rogrid_activity", json!({"event_id":id}));
    assert!(
        detail.contains("caller: src/client/Hud.luau:2")
            && detail.contains("declared: src/server/Shop.luau:5"),
        "{detail}"
    );
    let path = json!({"path":"Shop.coins[\"007Bond\"]"});
    let state = tool(dir.path(), "rogrid_state", path.clone());
    assert!(
        state.contains("value: 240")
            && state.contains("viewers: [007Bond]")
            && state.contains("250 -> 240"),
        "{state}"
    );
    let mut second = open_ws(server.port());
    assert_eq!(exchange(&mut second, hello)["type"], "accepted");
    assert_eq!(exchange(&mut second, open)["throughSeq"], 2);
    drop(ws);
    // Exercise the real WS, HTTP and MCP decoders past their old size and nesting ceilings.
    let mut large = event.clone();
    large["args"] = json!(
        (0..10)
            .map(|i| json!({
                "name":format!("arg{i}"),"value":format!("{} end-{i}", "é".repeat(240))
            }))
            .collect::<Vec<_>>()
    );
    let mut deep = json!({"kind":"cut","reason":"depth"});
    for _ in 0..constants::LIVE_MAX_RECURSION_DEPTH {
        deep = json!({"kind":"table","entries":[{"key":"field","value":deep}],"count":1,"partial":false});
    }
    large["args"].as_array_mut().unwrap().extend([
        json!({"name":"nested","value":deep}),
        json!({"name":"text","value":format!("{} end-of-message", "é".repeat(300_000))}),
    ]);
    let ack = exchange(&mut second, batch(3, json!([large]), false));
    assert_eq!(ack["throughSeq"], 3, "{ack}");
    let newest = server.state().status_response().live[0].newest_id.unwrap();
    let large_detail = tool(dir.path(), "rogrid_activity", json!({"event_id":newest}));
    assert!(
        large_detail.len() > 600_000
            && large_detail.contains("end-9")
            && large_detail.contains("end-of-message")
            && large_detail.contains("<max depth>")
            && large_detail.contains("Some values were shortened during capture.")
    );
    assert_eq!(
        exchange(&mut contender, other_open.clone())["type"],
        "live_conflict"
    );
    let stopped = exchange(&mut second, batch(4, json!([]), true));
    assert_eq!(stopped["throughSeq"], 4);
    write_file(
        dir.path(),
        "src/client/Hud.luau",
        "--!strict\nreturn {new=true}\n",
    );
    let updated = compile(&options).unwrap();
    assert_ne!(*build, updated.dev.as_ref().unwrap().build);
    server
        .state()
        .update_from_compile(&updated, ActiveSync::new());
    server.state().update_compile_error("invalid project");
    for (name, args) in [
        ("rogrid_status", json!({})),
        ("rogrid_state", path),
        ("rogrid_activity", json!({"event_id":id})),
    ] {
        let text = tool(dir.path(), name, args);
        assert!(
            text.contains("OUT OF DATE")
                && text.contains("BUILD FAILED")
                && text.contains("stopped at"),
            "{text}"
        );
    }
    assert_eq!(exchange(&mut contender, other_open)["type"], "live_ready");
    assert_eq!(server.state().status_response().conflicting_owners, 0);
    assert!(tool(dir.path(), "rogrid_activity", json!({"event_id":id})).contains("stopped at"));
    assert!(
        tool(
            dir.path(),
            "rogrid_activity",
            json!({"show":"all","after_id":id})
        )
        .contains("A new Play session started")
    );
    let release = compile(&CompileOptions {
        emit_mode: EmitMode::Release,
        ..options
    })
    .unwrap();
    assert!(release.dev.is_none());
    for (path, text) in release.emit_plan.files() {
        for needle in [
            "_Inspector",
            "__ROGRID_",
            "__NET_",
            "__STATE_",
            "RoGridBuild",
            "recorder",
            "EXPOSE_SERVER_ERRORS",
            "beginCall",
            "IsStudio()",
            "finishCall",
        ] {
            assert!(
                !path.to_string_lossy().contains(needle) && !text.contains(needle),
                "{}: {needle}",
                path.display()
            );
        }
    }
    assert!(
        !dir.path()
            .join(".rogrid/out/ServerScriptService/RoGrid/_Inspector.luau")
            .exists()
    );
}

#[test]
fn studio_socket_cannot_repeat_hello_or_switch_identity() {
    let dir = TempDir::new("live-identity");
    let cfg = rogrid::config::parse_str("[project]\nname='studio'\n").unwrap();
    let server = CompanionServer::start(dir.path(), &cfg, 0).unwrap();
    for (field, value) in [
        ("type", "hello"),
        ("instanceId", "other"),
        ("mode", "play_server"),
    ] {
        let mut ws = open_ws(server.port());
        let mut msg = json!({
            "type":"hello","mode":"edit","project":"studio","instanceId":field,
            "protocolVersion":constants::COMPANION_PROTOCOL_VERSION
        });
        assert_eq!(exchange(&mut ws, msg.clone())["type"], "accepted");
        msg["type"] = json!("identity");
        msg[field] = json!(value);
        let reply = exchange(&mut ws, msg);
        assert_eq!(reply["type"], "rejected", "{reply}");
        assert_eq!(reply["retryable"], false);
    }
}

#[cfg(unix)]
#[test]
fn dev_build_stamp_tracks_linked_packages_and_configuration() {
    let project = TempDir::new("build-inputs");
    let packages = TempDir::new("linked-packages");
    write_file(project.path(), "rogrid.toml", "[project]\nname='build'\n");
    write_file(project.path(), "src/server/M.luau", "return {}\n");
    write_file(packages.path(), "Package.luau", "return 1\n");
    std::os::unix::fs::symlink(
        packages.path(),
        project.path().join(constants::WALLY_SHARED_DIR),
    )
    .unwrap();
    let stamp = || {
        compile(&CompileOptions {
            root_dir: project.path().into(),
            out_dir: Some(project.path().into()),
            emit_mode: EmitMode::Dev,
        })
        .unwrap()
        .dev
        .unwrap()
        .build
    };
    let first = stamp();
    assert_eq!(first, stamp());
    write_file(packages.path(), "Package.luau", "return 2\n");
    let second = stamp();
    assert_ne!(first, second);
    write_file(project.path(), "rogrid.toml", "[project]\nname='changed'\n");
    assert_ne!(second, stamp());
}

#[test]
fn live_http_queries_and_loopback_policy() {
    let dir = TempDir::new("live-http");
    let cfg = rogrid::config::parse_str("[project]\nname='http'\n").unwrap();
    let server = CompanionServer::start(dir.path(), &cfg, 0).unwrap();
    let port = server.port();
    let get = |path: &str, headers: &str| {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        write!(
            s,
            "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n{headers}\r\n"
        )
        .unwrap();
        let mut text = String::new();
        s.read_to_string(&mut text).unwrap();
        text
    };
    for path in [
        constants::PING_PATH,
        constants::STATUS_PATH,
        constants::SCHEMA_PATH,
        constants::LIVE_ACTIVITY_PATH,
        constants::LIVE_STATE_PATH,
        constants::COMPANION_WS_PATH,
    ] {
        for header in [
            "Sec-Fetch-Site: same-origin",
            "Sec-Fetch-Site: same-site",
            "Sec-Fetch-Site: cross-site",
            "Sec-Fetch-Site: none, none",
            "Sec-Fetch-Site: none\r\nSec-Fetch-Site: none",
            "Origin: null",
            "Origin:",
            "Host: localhost",
        ] {
            let reply = get(path, &format!("{header}\r\n"));
            assert!(reply.starts_with("HTTP/1.1 403"), "{header}: {reply}");
        }
        if path != constants::COMPANION_WS_PATH {
            for headers in ["", "Sec-Fetch-Site: none\r\n"] {
                let reply = get(path, headers);
                assert!(
                    reply.starts_with("HTTP/1.1 200") && reply.contains("cache-control: no-store"),
                    "{reply}"
                );
            }
        }
    }
    for path in [
        "/v1/live/state?path=%FF",
        "/v1/live/state?path=%0x",
        "/v1/live/state?path=abc%",
        "/v1/live/activity?limit=1&limit=2",
        "/v1/live/activity?event_id=1&show=all",
        "/v1/schema?place=",
        "/v1/schema?unknown=yes",
        "/v1/live/activity?after_id=-1",
        "/v1/live/activity?show=all&%73how=logs",
    ] {
        let reply = get(path, "");
        assert!(
            reply.starts_with("HTTP/1.1 400") && reply.contains("\"error\""),
            "{path} {reply}"
        );
    }
    let long = format!("/v1/live/activity?match={}", "a".repeat(13_000));
    assert!(get(&long, "").starts_with("HTTP/1.1 200"));
}
