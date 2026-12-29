pub mod client;
mod format;

use crate::{
    companion::{state::DiagnosticEntry, telemetry::*},
    compiler::{CompileOptions, EmitMode, compile},
    config,
    constants::*,
};
use client::{CompanionClient, CompanionClientError};
use serde_json::{Value, json};
use std::io::{self, BufRead, Read, Write};
use std::path::Path;

pub fn run_stdio(root: &Path) -> io::Result<()> {
    serve(root, io::stdin().lock(), io::stdout().lock())
}
fn serve(root: &Path, mut input: impl BufRead, mut out: impl Write) -> io::Result<()> {
    let mut native = false;
    let mut line = Vec::new();
    loop {
        line.clear();
        let n = input
            .by_ref()
            .take((MCP_INPUT_BYTES + 1) as u64)
            .read_until(b'\n', &mut line)?;
        if n == 0 {
            break;
        }
        if line.last() == Some(&b'\n') {
            line.pop();
        }
        if let Some(reply) = handle(root, &line, &mut native) {
            serde_json::to_writer(&mut out, &reply)?;
            out.write_all(b"\n")?;
            out.flush()?;
        }
        // Answer oversize lines before draining. A client may still be
        // waiting for an error while holding the pipe open.
        if line.len() > MCP_INPUT_BYTES {
            input.skip_until(b'\n')?;
        }
    }
    Ok(())
}
pub fn handle_request_json(root: &Path, raw: &str) -> Option<Value> {
    handle(root, raw.as_bytes(), &mut false)
}
fn error(id: &Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
}
fn handle(root: &Path, line: &[u8], native: &mut bool) -> Option<Value> {
    let invalid = || Some(error(&Value::Null, -32600, "Invalid request"));
    if line.len() > MCP_INPUT_BYTES {
        return invalid();
    }
    if std::str::from_utf8(line).is_ok_and(|s| s.trim().is_empty()) {
        return None;
    }
    let Ok(req) = serde_json::from_slice::<Value>(line) else {
        return Some(error(&Value::Null, -32700, "Parse error"));
    };
    let Some(method) = req["method"].as_str() else {
        return invalid();
    };
    if req["jsonrpc"] != "2.0" {
        return invalid();
    }
    let id = req.get("id")?;
    if !(id.is_string() || id.is_i64() || id.is_u64()) {
        return invalid();
    }
    let params = &req["params"];
    let bad = || Some(error(id, -32602, "Invalid parameters"));
    if req.get("params").is_some_and(|p| !p.is_object()) {
        return bad();
    }
    let meta = &params["_meta"];
    let version = meta.get("io.modelcontextprotocol/protocolVersion");
    let capabilities = meta.get("io.modelcontextprotocol/clientCapabilities");
    let modern = method == "server/discover"
        || version.is_some()
        || capabilities.is_some()
        || (*native && method != "initialize");
    if modern {
        let Some(requested) = version.and_then(Value::as_str) else {
            return bad();
        };
        if requested != MCP_NATIVE {
            let mut reply = error(id, -32022, "Unsupported protocol version");
            reply["error"]["data"] = json!({"supported":[MCP_NATIVE],"requested":requested});
            return Some(reply);
        }
        if !capabilities.is_some_and(Value::is_object) {
            return bad();
        }
    }
    let info = json!({"name":MCP_SERVER_NAME,"version":env!("CARGO_PKG_VERSION")});
    let mut result = match method {
        "server/discover" => {
            *native = true;
            json!({"supportedVersions":[MCP_NATIVE],"capabilities":{"tools":{}},"_meta":{"io.modelcontextprotocol/serverInfo":info},"instructions":MCP_INSTRUCTIONS})
        }
        "initialize" => {
            *native = false;
            let version = params["protocolVersion"]
                .as_str()
                .filter(|v| MCP_PROTOCOL_VERSIONS.contains(v))
                .unwrap_or(MCP_PROTOCOL_FALLBACK);
            json!({"protocolVersion":version,"capabilities":{"tools":{}},"serverInfo":info,"instructions":MCP_INSTRUCTIONS})
        }
        "ping" => json!({}),
        "tools/list" => catalog(),
        "tools/call" => {
            let Some(name) = params["name"].as_str() else {
                return bad();
            };
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            if !args.is_object() {
                return bad();
            }
            let result = match name {
                "rogrid_status" if args == json!({}) => status(root),
                "rogrid_status" => Err("rogrid_status takes no arguments.".into()),
                "rogrid_schema" => SchemaQuery::parse(args).and_then(|q| schema(root, &q)),
                "rogrid_activity" => ActivityQuery::parse(args).and_then(|q| {
                    fetch(root, |c| c.fetch_activity(&q), |r| format::activity(r, &q))
                }),
                "rogrid_state" => StateQuery::parse(args)
                    .and_then(|q| fetch(root, |c| c.fetch_state(&q), |r| format::state(r, &q))),
                _ => return Some(error(id, -32602, "Unknown tool")),
            };
            let failed = result.is_err();
            let text = result.unwrap_or_else(|e| e);
            json!({"content":[{"type":"text","text":text}],"isError":failed})
        }
        _ => return Some(error(id, -32601, "Method not found")),
    };
    if modern && matches!(method, "server/discover" | "tools/list" | "tools/call") {
        result["resultType"] = json!("complete");
        if method != "tools/call" {
            result["ttlMs"] = json!(MCP_CACHE_TTL_MS);
            result["cacheScope"] = json!("private");
        }
    }
    Some(json!({"jsonrpc":"2.0","id":id,"result":result}))
}
fn configuration(root: &Path) -> Result<config::ProjectConfig, String> {
    config::load(root).map_err(|_| {
        "Could not read rogrid.toml. Run rogrid mcp in a RoGrid project or pass --path <dir>."
            .into()
    })
}
fn failure(e: CompanionClientError) -> String {
    match e {
        CompanionClientError::BadRequest(s) => safe(&s),
        _ => "Companion could not answer. Check rogrid dev.".into(),
    }
}
fn fetch<T>(
    root: &Path,
    get: impl FnOnce(CompanionClient) -> Result<T, CompanionClientError>,
    render: impl FnOnce(T) -> String,
) -> Result<String, String> {
    match CompanionClient::from_project(root).and_then(get) {
        Ok(value) => Ok(render(value)),
        Err(CompanionClientError::NotRunning) => Ok(format!(
            "{}: rogrid dev is offline. Start rogrid dev in this project to read Play data.",
            safe(&configuration(root)?.project.name)
        )),
        Err(e) => Err(failure(e)),
    }
}
fn status(root: &Path) -> Result<String, String> {
    match CompanionClient::from_project(root).and_then(|c| c.fetch_status()) {
        Ok(s) => Ok(format::status(s)),
        Err(CompanionClientError::NotRunning) => Ok(format::offline(configuration(root)?)),
        Err(e) => Err(failure(e)),
    }
}
fn schema(root: &Path, q: &SchemaQuery) -> Result<String, String> {
    match CompanionClient::from_project(root).and_then(|c| c.fetch_schema(q)) {
        Ok(s) => {
            let Some(good) = s.last_good_revision else {
                return Err("No successful build yet. Check rogrid_status.".into());
            };
            let label = if s.stale {
                format!("build {good}, latest build {} failed", s.revision)
            } else {
                format!("build {good}")
            };
            return Ok(format::schema(
                &s.project,
                q,
                &label,
                crate::compiler::ProjectSchema {
                    endpoints: s.endpoints,
                    states: s.states,
                },
            ));
        }
        Err(CompanionClientError::NotRunning) => {}
        Err(e) => return Err(failure(e)),
    }
    let cfg = configuration(root)?;
    validate_declared_place(q.place.as_deref(), cfg.places.keys()).map_err(|e| safe(&e))?;
    let out = compile(&CompileOptions {
        root_dir: root.to_path_buf(),
        out_dir: None,
        emit_mode: EmitMode::Release,
    })
    .map_err(|_| "Could not read project files. Check rogrid_status.")?;
    if out.diagnostics.has_errors() {
        let errors = out
            .diagnostics
            .items()
            .iter()
            .map(DiagnosticEntry::from_diagnostic)
            .map(|d| format::format_diagnostic_line(&d))
            .collect::<Vec<_>>();
        return Err(format!(
            "Project has compile errors:\n{}",
            errors.join("\n")
        ));
    }
    Ok(format::schema(
        &cfg.project.name,
        q,
        "offline check",
        out.schema.filter(q.place.as_deref(), q.search.as_deref()),
    ))
}
fn catalog() -> Value {
    json!({
      "tools": [
        {
          "name": "rogrid_status",
          "description": "Check the latest build, diagnostics, places, Studio sessions, sync ports and Play freshness.",
          "inputSchema": {"type":"object","properties":{},"additionalProperties":false},
          "annotations": {"readOnlyHint":true,"openWorldHint":false}
        },
        {
          "name": "rogrid_schema",
          "description": "List declared remotes and stores with types, options and source lines. Works offline.",
          "inputSchema": {
            "type":"object",
            "properties":{
              "match":{"type":"string","minLength":1,"description":"Case-insensitive text in a name, signature or source path. Omit for all."},
              "place":{"type":"string","minLength":1,"description":"Exact declared place name. Omit for all places."}
            },
            "additionalProperties":false
          },
          "annotations": {"readOnlyHint":true,"openWorldHint":false}
        },
        {
          "name": "rogrid_activity",
          "description": "Read the current or last Play session. Problems are grouped. Use all for a timeline or event_id for one occurrence.",
          "inputSchema": {
            "type":"object",
            "properties":{
              "show":{"type":"string","enum":MCP_SHOW_VALUES,"default":MCP_DEFAULT_SHOW,"description":"Problems first by most recent occurrence. Other views show events in time order."},
              "event_id":{"type":"integer","minimum":1,"maximum":LIVE_SAFE_INTEGER,"description":"Inspect one displayed #ID as a number. Combine only with place."},
              "after_id":{"type":"integer","minimum":0,"maximum":LIVE_SAFE_INTEGER,"description":"Only events newer than this numeric #ID, exclusive. IDs advance across Play runs while rogrid dev runs. Omit for recent activity. Use 0 for the beginning of the retained run."},
              "match":{"type":"string","minLength":1,"description":"Case-insensitive text in a name, player, path, source, argument, value or message. Omit for all."},
              "place":{"type":"string","minLength":1,"description":"Exact declared place. Omit to use the only playing place or only retained run."},
              "limit":{"type":"integer","minimum":1,"default":LIVE_DEFAULT_LIMIT,"description":"Maximum number of groups or timeline rows, including busy summaries."}
            },
            "additionalProperties":false
          },
          "annotations": {"readOnlyHint":true,"openWorldHint":false}
        },
        {
          "name": "rogrid_state",
          "description": "Read server state and effective viewers from the current or last Play session. Omit path for an overview.",
          "inputSchema": {
            "type":"object",
            "properties":{
              "path":{"type":"string","minLength":1,"description":"Copy a store or row path from the overview, such as Shop.coins.Sam. Append fields or [1] to inspect children."},
              "place":{"type":"string","minLength":1,"description":"Exact declared place. Omit to use the only playing place or only retained run."},
              "limit":{"type":"integer","minimum":1,"default":LIVE_DEFAULT_LIMIT,"description":"Maximum stores, rows or immediate children to show at this path."}
            },
            "additionalProperties":false
          },
          "annotations": {"readOnlyHint":true,"openWorldHint":false}
        }
      ]
    })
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
            vec![
                "rogrid_status",
                "rogrid_schema",
                "rogrid_activity",
                "rogrid_state"
            ]
        );

        let schema = handle_request_json(
            &dir,
            r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"rogrid_schema","arguments":{"place":"lobby"}}}"#,
        )
        .unwrap();
        let body = schema["result"]["content"][0]["text"].as_str().unwrap();
        assert!(
            body.contains("demo-game") && body.contains(":buy(") && body.contains(":coins"),
            "{body}"
        );
        assert!(schema["result"].get("structuredContent").is_none());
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

#[cfg(test)]
mod protocol_tests {
    use super::*;
    fn request(v: Value) -> Value {
        handle_request_json(Path::new("."), &v.to_string()).unwrap()
    }
    #[test]
    fn exact_negotiation_and_notification_silence() {
        for version in MCP_PROTOCOL_VERSIONS
            .iter()
            .copied()
            .chain(["2025-01-01", "bad"])
        {
            let response = request(
                json!({"jsonrpc":"2.0","id":"init","method":"initialize","params":{"protocolVersion":version}}),
            );
            assert_eq!(
                response["result"]["protocolVersion"],
                if MCP_PROTOCOL_VERSIONS.contains(&version) {
                    version
                } else {
                    MCP_PROTOCOL_FALLBACK
                }
            );
        }
        let value = request(
            json!({"jsonrpc":"2.0","id":"list","method":"tools/list","params":{"_meta":{"io.modelcontextprotocol/protocolVersion":MCP_NATIVE,"io.modelcontextprotocol/clientCapabilities":{}}}}),
        );
        assert_eq!(value["result"]["resultType"], "complete");
        assert_eq!(
            handle_request_json(
                Path::new("."),
                r#"{"jsonrpc":"2.0","method":"notifications/cancelled"}"#
            ),
            None
        );
    }
    #[test]
    fn native_metadata_is_checked_before_dispatch() {
        for method in ["server/discover", "tools/list", "tools/call", "ping"] {
            let mut req = json!({"jsonrpc":"2.0","id":9,"method":method,"params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"2099-01-01"}}});
            let err = &request(req.clone())["error"];
            assert_eq!(err["code"], -32022);
            assert_eq!(
                err["data"],
                json!({"supported":[MCP_NATIVE],"requested":"2099-01-01"})
            );
            req["params"]["_meta"]["io.modelcontextprotocol/protocolVersion"] = json!(MCP_NATIVE);
            assert_eq!(request(req.clone())["error"]["code"], -32602);
            req["params"]["_meta"]["io.modelcontextprotocol/clientCapabilities"] = json!([]);
            assert_eq!(request(req.clone())["error"]["code"], -32602);
            req["params"]["_meta"] = json!({"io.modelcontextprotocol/clientCapabilities":{}});
            assert_eq!(request(req)["error"]["code"], -32602);
        }
    }
    #[test]
    fn positive_limits_and_long_filters_have_no_catalog_ceiling() {
        let catalog = catalog();
        for tool in catalog["tools"].as_array().unwrap() {
            let properties = &tool["inputSchema"]["properties"];
            for key in ["path", "place", "match"] {
                assert!(properties[key].get("maxLength").is_none());
            }
            if let Some(limit) = properties.get("limit") {
                assert_eq!(limit["minimum"], 1);
                assert_eq!(limit["default"], LIVE_DEFAULT_LIMIT);
                assert!(limit.get("maximum").is_none());
            }
        }
        let long = "x".repeat(3000);
        let q = ActivityQuery::parse(json!({"place":long,"match":long,"limit":1_000_000})).unwrap();
        assert_eq!(q.limit, Some(1_000_000));
        assert_eq!(q.place.as_deref(), Some(long.as_str()));
        let path = format!("Shop.coins{}", "[123]".repeat(200));
        assert!(StateQuery::parse(json!({"path":path,"limit":10_001})).is_ok());
    }
    #[test]
    fn invalid_envelopes_and_tool_arguments_are_distinct() {
        for bad in [
            json!({"method":"ping"}),
            json!(false),
            json!({"jsonrpc":"2.0","method":1}),
            json!({"jsonrpc":"2.0","method":"ping","id":null}),
            json!({"jsonrpc":"2.0","method":"ping","id":2.5}),
        ] {
            let reply = request(bad);
            assert_eq!(reply["error"]["code"], -32600);
            assert_eq!(reply["id"], Value::Null);
        }
        let call = |name: &str, args: Value| {
            request(
                json!({"jsonrpc":"2.0","id":42,"method":"tools/call","params":{"name":name,"arguments":args}}),
            )
        };
        for v in [Value::Null, json!(false), json!([])] {
            assert_eq!(call("rogrid_activity", v)["error"]["code"], -32602);
        }
        assert_eq!(call("rogrid_places", json!({}))["error"]["code"], -32602);
        for bad in [
            json!({"show":null}),
            json!({"limit":"1"}),
            json!({"limit":0}),
            json!({"after_id":-1}),
            json!({"event_id":1,"limit":20}),
            json!({"event_id":1,"show":"problems"}),
            json!({"event_id":1.5}),
            json!({"match":" "}),
            json!({"match":"\u{0000}"}),
            json!({"extra":true}),
        ] {
            let r = call("rogrid_activity", bad);
            assert_eq!(r["result"]["isError"], true, "{r}");
        }
        assert_eq!(
            call("rogrid_state", json!({"path":"Game.stats[\"bad\\q\"]"}))["result"]["isError"],
            true
        );
    }
}
