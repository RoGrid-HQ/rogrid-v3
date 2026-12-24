use std::collections::BTreeMap;
use std::sync::RwLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::compiler::CompileOutput;
use crate::compiler::diagnostics::Severity;
use crate::compiler::layout::display_forward_slashes;
use crate::compiler::schema::{EndpointSchema, ProjectSchema, StateSchema};
use crate::config::ProjectConfig;
use crate::constants;

pub fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticEntry {
    pub severity: String,
    pub code: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub column: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompileSnapshot {
    pub status: String,
    pub error_count: usize,
    pub warning_count: usize,
    pub module_count: usize,
    pub diagnostics: Vec<DiagnosticEntry>,
    pub compiled_at_ms: u64,
    pub revision: u64,
}

impl Default for CompileSnapshot {
    fn default() -> Self {
        Self {
            status: "unknown".to_string(),
            error_count: 0,
            warning_count: 0,
            module_count: 0,
            diagnostics: Vec::new(),
            compiled_at_ms: 0,
            revision: 0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StudioSession {
    pub instance_id: String,
    pub mode: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub place: Option<String>,
    pub place_id: i64,
    pub game_id: i64,
    pub transport: String,
    pub connected_at_ms: u64,
    pub last_seen_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PingResponse {
    pub protocol_version: u32,
    pub project: String,
    pub places: Vec<String>,
    pub compile_status: String,
    pub error_count: usize,
    pub revision: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaceInfo {
    pub name: String,
    pub groups: Vec<String>,
    pub connected_sessions: Vec<StudioSession>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusResponse {
    pub protocol_version: u32,
    pub project: String,
    pub is_multi_place: bool,
    pub places: Vec<PlaceInfo>,
    pub compile: CompileSnapshot,
    pub sessions: Vec<StudioSession>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SchemaResponse {
    pub project: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub place: Option<String>,
    pub endpoints: Vec<EndpointSchema>,
    pub states: Vec<StateSchema>,
}

struct InnerState {
    project_name: String,
    places: BTreeMap<String, Vec<String>>,
    compile: CompileSnapshot,
    schema: ProjectSchema,
    sessions: BTreeMap<String, (u64, StudioSession)>,
}

pub struct CompanionState {
    inner: RwLock<InnerState>,
    next_conn_id: AtomicU64,
}

impl CompanionState {
    pub fn new(config: &ProjectConfig) -> Self {
        let places = config
            .places
            .iter()
            .map(|(name, cfg)| (name.clone(), cfg.groups.clone()))
            .collect();
        Self {
            inner: RwLock::new(InnerState {
                project_name: config.project.name.clone(),
                places,
                compile: CompileSnapshot::default(),
                schema: ProjectSchema::default(),
                sessions: BTreeMap::new(),
            }),
            next_conn_id: AtomicU64::new(1),
        }
    }

    pub fn next_connection_id(&self) -> u64 {
        self.next_conn_id.fetch_add(1, Ordering::Relaxed)
    }

    pub fn update_from_compile(&self, output: &CompileOutput) {
        let mut inner = self.inner.write().expect("companion state lock");
        inner.project_name = output.project.config.project.name.clone();
        inner.places = output
            .project
            .config
            .places
            .iter()
            .map(|(name, cfg)| (name.clone(), cfg.groups.clone()))
            .collect();

        let mut error_count = 0usize;
        let mut warning_count = 0usize;
        let diagnostics: Vec<DiagnosticEntry> = output
            .diagnostics
            .items()
            .iter()
            .map(|d| {
                let severity = match d.severity {
                    Severity::Error => {
                        error_count += 1;
                        "error"
                    }
                    Severity::Warning => {
                        warning_count += 1;
                        "warning"
                    }
                };
                DiagnosticEntry {
                    severity: severity.to_string(),
                    code: d.code.clone(),
                    message: d.message.clone(),
                    file: d.file.as_deref().map(display_forward_slashes),
                    line: d.span.map(|s| s.begin.line + 1),
                    column: d.span.map(|s| s.begin.column + 1),
                }
            })
            .collect();

        let next_rev = inner.compile.revision.saturating_add(1);
        inner.compile = CompileSnapshot {
            status: if error_count == 0 {
                "ok".to_string()
            } else {
                "error".to_string()
            },
            error_count,
            warning_count,
            module_count: output.project.modules.len(),
            diagnostics,
            compiled_at_ms: now_unix_ms(),
            revision: next_rev,
        };

        if error_count == 0 {
            inner.schema = output.schema.clone();
        }
    }

    pub fn update_compile_error(&self, message: &str) {
        let mut inner = self.inner.write().expect("companion state lock");
        let next_rev = inner.compile.revision.saturating_add(1);
        inner.compile = CompileSnapshot {
            status: "error".to_string(),
            error_count: 1,
            warning_count: 0,
            module_count: 0,
            diagnostics: vec![DiagnosticEntry {
                severity: "error".to_string(),
                code: "config/error".to_string(),
                message: message.to_string(),
                file: Some(constants::CONFIG_FILE_NAME.to_string()),
                line: None,
                column: None,
            }],
            compiled_at_ms: now_unix_ms(),
            revision: next_rev,
        };
    }

    pub fn upsert_session(&self, connection_id: u64, mut session: StudioSession) -> bool {
        let now = now_unix_ms();
        let mut inner = self.inner.write().expect("companion state lock");

        if let Some((_, existing)) = inner.sessions.get(&session.instance_id) {
            session.connected_at_ms = existing.connected_at_ms;
        } else {
            if inner.sessions.len() >= constants::COMPANION_MAX_SESSIONS {
                return false;
            }
            session.connected_at_ms = now;
        }
        session.last_seen_ms = now;
        inner
            .sessions
            .insert(session.instance_id.clone(), (connection_id, session));
        true
    }

    /// Removes `instance_id` only if it is still owned by `connection_id`, so an old closing
    /// WebSocket can never delete a newer reconnected session that reused the same `instance_id`.
    pub fn remove_session(&self, instance_id: &str, connection_id: u64) {
        let mut inner = self.inner.write().expect("companion state lock");
        if inner
            .sessions
            .get(instance_id)
            .is_some_and(|(owner_id, _)| *owner_id == connection_id)
        {
            inner.sessions.remove(instance_id);
        }
    }

    pub fn compile_revision(&self) -> u64 {
        self.inner
            .read()
            .expect("companion state lock")
            .compile
            .revision
    }

    pub fn ping_response(&self) -> PingResponse {
        let inner = self.inner.read().expect("companion state lock");
        PingResponse {
            protocol_version: constants::COMPANION_PROTOCOL_VERSION,
            project: inner.project_name.clone(),
            places: inner.places.keys().cloned().collect(),
            compile_status: inner.compile.status.clone(),
            error_count: inner.compile.error_count,
            revision: inner.compile.revision,
        }
    }

    pub fn status_response(&self) -> StatusResponse {
        let inner = self.inner.read().expect("companion state lock");
        let sessions: Vec<StudioSession> = inner
            .sessions
            .values()
            .map(|(_, session)| session.clone())
            .collect();
        let is_multi_place = !inner.places.is_empty();

        let places = inner
            .places
            .iter()
            .map(|(name, groups)| {
                let connected_sessions = sessions
                    .iter()
                    .filter(|s| s.place.as_deref() == Some(name.as_str()))
                    .cloned()
                    .collect();
                PlaceInfo {
                    name: name.clone(),
                    groups: groups.clone(),
                    connected_sessions,
                }
            })
            .collect();

        StatusResponse {
            protocol_version: constants::COMPANION_PROTOCOL_VERSION,
            project: inner.project_name.clone(),
            is_multi_place,
            places,
            compile: inner.compile.clone(),
            sessions,
        }
    }

    pub fn schema_response(&self, place: Option<&str>) -> SchemaResponse {
        let inner = self.inner.read().expect("companion state lock");
        let filtered = inner.schema.filtered_for_place(place);
        SchemaResponse {
            project: inner.project_name.clone(),
            place: place.map(ToString::to_string),
            endpoints: filtered.endpoints,
            states: filtered.states,
        }
    }
}
