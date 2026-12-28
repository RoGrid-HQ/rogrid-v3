pub mod client;

use std::io::{self, BufRead, Write};
use std::path::Path;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::compiler::{CompileOptions, EmitMode, compile};
use crate::config;
use crate::constants;
use client::{CompanionClient, CompanionClientError};

#[derive(Debug, Deserialize)]
struct JsonRpcRequest {
    #[allow(dead_code)]
    jsonrpc: Option<String>,
    #[serde(default)]
    id: Option<Value>,
    method: String,
    #[serde(default)]
    params: Value,
}

/// Runs the RoGrid stdio MCP server (newline-delimited JSON-RPC 2.0 on stdin/stdout).
pub fn run_stdio(project_root: &Path) -> io::Result<()> {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut out = stdout.lock();

    for line in stdin.lock().lines() {
        let line = line?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        let response = match serde_json::from_str::<JsonRpcRequest>(trimmed) {
            Ok(req) => handle_request(project_root, req),
            Err(err) => Some(json!({
                "jsonrpc": "2.0",
                "id": Value::Null,
                "error": {
                    "code": -32700,
                    "message": format!("parse error: {err}")
                }
            })),
        };

        if let Some(resp) = response {
            let encoded = serde_json::to_string(&resp)
                .map_err(|err| io::Error::other(format!("serialize mcp response: {err}")))?;
            writeln!(out, "{encoded}")?;
            out.flush()?;
        }
    }

    Ok(())
}

pub fn handle_request_json(project_root: &Path, raw: &str) -> Option<Value> {
    let req: JsonRpcRequest = serde_json::from_str(raw).ok()?;
    handle_request(project_root, req)
}

fn handle_request(project_root: &Path, req: JsonRpcRequest) -> Option<Value> {
    // Notifications have no `id` and must not receive a JSON-RPC response.
    let id = req.id?;

    let result = match req.method.as_str() {
        "initialize" => Ok(json!({
            "protocolVersion": constants::MCP_PROTOCOL_VERSION,
            "capabilities": {
                "tools": {}
            },
            "serverInfo": {
                "name": constants::MCP_SERVER_NAME,
                "version": env!("CARGO_PKG_VERSION")
            }
        })),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tool_definitions() })),
        "tools/call" => {
            let name = req.params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = req
                .params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            Ok(dispatch_tool(project_root, name, &args))
        }
        other => Err((-32601, format!("method not found: {other}"))),
    };

    Some(match result {
        Ok(value) => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": value,
        }),
        Err((code, message)) => json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": {
                "code": code,
                "message": message,
            }
        }),
    })
}

fn tool_definitions() -> Value {
    json!([
        {
            "name": "rogrid_status",
            "description": "Returns live `rogrid dev` status, latest build diagnostics, active sync tools and ports, declared places, and connected Roblox Studio sessions.",
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }
        },
        {
            "name": "rogrid_places",
            "description": "Lists declared places and groups from `rogrid.toml` along with any Roblox Studio sessions currently connected to each place.",
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }
        },
        {
            "name": "rogrid_schema",
            "description": "Lists declared `@rogrid/net` remotes and `@rogrid/state` stores (types, options, visibility, source file). Optionally filters by `place` in multi-place projects.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "place": {
                        "type": "string",
                        "description": "Optional place name from `rogrid.toml` to filter remotes and states."
                    }
                },
                "additionalProperties": false
            }
        }
    ])
}

fn dispatch_tool(project_root: &Path, name: &str, args: &Value) -> Value {
    match name {
        "rogrid_status" => tool_ok(handle_status(project_root)),
        "rogrid_places" => tool_ok(handle_places(project_root)),
        "rogrid_schema" => {
            let place = args
                .get("place")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty());
            match handle_schema(project_root, place) {
                Ok(val) => tool_ok(val),
                Err(msg) => tool_error(msg),
            }
        }
        other => tool_error(format!("unknown tool `{other}`")),
    }
}

fn tool_ok(payload: Value) -> Value {
    let text = serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".to_string());
    json!({
        "content": [
            {
                "type": "text",
                "text": text
            }
        ],
        "structuredContent": payload,
        "isError": false
    })
}

fn tool_error(message: String) -> Value {
    json!({
        "content": [
            {
                "type": "text",
                "text": message
            }
        ],
        "isError": true
    })
}

fn handle_status(project_root: &Path) -> Value {
    match CompanionClient::from_project(project_root).and_then(|c| c.fetch_status()) {
        Ok(status) => {
            let mut response = json!({
                "running": true,
                "protocolVersion": status.protocol_version,
                "project": status.project,
                "isMultiPlace": status.is_multi_place,
                "places": status.places,
                "compile": status.compile,
                "sessions": status.sessions,
            });
            if let Some(sync) = status.sync {
                response["sync"] = json!(sync);
            }
            response
        }
        Err(CompanionClientError::NotRunning) => offline_status(project_root, None),
        Err(CompanionClientError::BadRequest(err)) | Err(CompanionClientError::Http(err)) => {
            offline_status(project_root, Some(err))
        }
    }
}

fn places_from_config(cfg: &config::ProjectConfig) -> Vec<Value> {
    cfg.places
        .iter()
        .map(|(name, place)| {
            let mut obj = serde_json::Map::new();
            obj.insert("name".into(), json!(name));
            obj.insert("groups".into(), json!(place.groups));
            if !place.place_ids.is_empty() {
                obj.insert("placeIds".into(), json!(place.place_ids));
            }
            obj.insert("connectedSessions".into(), json!([]));
            Value::Object(obj)
        })
        .collect()
}

fn offline_status(project_root: &Path, error: Option<String>) -> Value {
    match config::load(project_root) {
        Ok(cfg) => json!({
            "running": false,
            "project": cfg.project.name,
            "isMultiPlace": cfg.is_multi_place(),
            "places": places_from_config(&cfg),
            "sessions": [],
            "error": error,
            "hint": "Start `rogrid dev` in this project to connect Roblox Studio."
        }),
        Err(cfg_err) => json!({
            "running": false,
            "error": error.unwrap_or_else(|| cfg_err.to_string()),
            "hint": "Run `rogrid mcp` inside a RoGrid project directory or pass `--path <dir>`."
        }),
    }
}

fn handle_places(project_root: &Path) -> Value {
    if let Ok(status) = CompanionClient::from_project(project_root).and_then(|c| c.fetch_status()) {
        return json!({
            "running": true,
            "project": status.project,
            "isMultiPlace": status.is_multi_place,
            "places": status.places,
            "unassignedSessions": status
                .sessions
                .into_iter()
                .filter(|s| s.place.is_none())
                .collect::<Vec<_>>(),
        });
    }

    match config::load(project_root) {
        Ok(cfg) => json!({
            "running": false,
            "project": cfg.project.name,
            "isMultiPlace": cfg.is_multi_place(),
            "places": places_from_config(&cfg),
            "unassignedSessions": [],
            "hint": "Start `rogrid dev` to see live connected Roblox Studio sessions."
        }),
        Err(err) => json!({
            "running": false,
            "error": err.to_string(),
        }),
    }
}

fn handle_schema(project_root: &Path, place: Option<&str>) -> Result<Value, String> {
    match CompanionClient::from_project(project_root).and_then(|c| c.fetch_schema(place)) {
        Ok(schema) => {
            return Ok(json!({
                "source": "live",
                "project": schema.project,
                "place": schema.place,
                "compileStatus": schema.compile_status,
                "stale": schema.stale,
                "errorCount": schema.error_count,
                "endpoints": schema.endpoints,
                "states": schema.states,
            }));
        }
        Err(CompanionClientError::BadRequest(msg)) => return Err(msg),
        Err(CompanionClientError::NotRunning | CompanionClientError::Http(_)) => {}
    }

    // Fallback: run an in-memory check compile with zero disk writes so agents still get
    // full typed schema even when `rogrid dev` is not running.
    let output = compile(&CompileOptions {
        root_dir: project_root.to_path_buf(),
        out_dir: None,
        emit_mode: EmitMode::Release,
    })
    .map_err(|err| err.to_string())?;

    if output.diagnostics.has_errors() {
        let summary: Vec<String> = output
            .diagnostics
            .items()
            .iter()
            .filter(|d| d.severity == crate::compiler::diagnostics::Severity::Error)
            .take(5)
            .map(|d| match (&d.file, d.span) {
                (Some(file), Some(span)) => {
                    format!(
                        "{}:{}: [{}] {}",
                        file.display(),
                        span.begin.line + 1,
                        d.code,
                        d.message
                    )
                }
                (Some(file), None) => format!("{}: [{}] {}", file.display(), d.code, d.message),
                _ => format!("[{}] {}", d.code, d.message),
            })
            .collect();
        return Err(format!(
            "cannot build schema because the project has compile errors:\n{}",
            summary.join("\n")
        ));
    }

    if let Some(target_place) = place {
        if !output.project.config.is_multi_place() {
            return Err(format!(
                "project `{}` is single-place and does not declare place `{target_place}`",
                output.project.config.project.name
            ));
        }
        if !output.project.config.places.contains_key(target_place) {
            return Err(format!(
                "unknown place `{target_place}` (declared places: {})",
                output
                    .project
                    .config
                    .places
                    .keys()
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
    }

    let snapshot = output.schema.filtered_for_place(place);
    Ok(json!({
        "source": "static",
        "project": output.project.config.project.name,
        "place": place,
        "endpoints": snapshot.endpoints,
        "states": snapshot.states,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_temp_dir(label: &str) -> std::path::PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("rogrid-mcp-{label}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn mcp_initialize_list_and_static_schema_work_offline() {
        let dir = unique_temp_dir("offline");
        fs::write(
            dir.join("rogrid.toml"),
            r#"
[project]
name = "demo-game"

[places.lobby]
groups = []
"#,
        )
        .unwrap();
        fs::create_dir_all(dir.join("src/server")).unwrap();
        fs::create_dir_all(dir.join("places/lobby/server")).unwrap();
        fs::write(
            dir.join("src/server/Shop.luau"),
            r#"
--!strict
local Net = require("@rogrid/net")
local State = require("@rogrid/state")

local coins = State.player(0)

local Shop = {}
Shop.coins = coins
Shop.buy = Net.remote(function(player: Player, itemId: string): boolean
    return itemId ~= ""
end)

return Shop
"#,
        )
        .unwrap();

        let init = handle_request_json(
            &dir,
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#,
        )
        .unwrap();
        assert_eq!(init["result"]["serverInfo"]["name"], "rogrid");

        let tools = handle_request_json(
            &dir,
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}"#,
        )
        .unwrap();
        let tool_names: Vec<&str> = tools["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        assert_eq!(
            tool_names,
            vec!["rogrid_status", "rogrid_places", "rogrid_schema"]
        );

        let schema = handle_request_json(
            &dir,
            r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"rogrid_schema","arguments":{"place":"lobby"}}}"#,
        )
        .unwrap();
        let structured = &schema["result"]["structuredContent"];
        assert_eq!(structured["project"], "demo-game");
        assert_eq!(structured["endpoints"][0]["name"], "buy");
        assert_eq!(structured["states"][0]["name"], "coins");

        // Introducing a syntax error must make offline `rogrid_schema` return an error
        // instead of silently returning an empty schema.
        fs::write(dir.join("src/server/Broken.luau"), "local x =\n").unwrap();
        let broken = handle_request_json(
            &dir,
            r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"rogrid_schema","arguments":{}}}"#,
        )
        .unwrap();
        assert_eq!(broken["result"]["isError"], true);
        assert!(
            broken["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("compile errors")
        );

        let _ = fs::remove_dir_all(&dir);
    }
}
