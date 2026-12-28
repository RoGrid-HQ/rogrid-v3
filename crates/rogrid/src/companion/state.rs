use std::collections::BTreeMap;
use std::sync::RwLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tokio::sync::{broadcast, mpsc};

use crate::compiler::CompileOutput;
use crate::compiler::diagnostics::Severity;
use crate::compiler::layout::display_forward_slashes;
use crate::compiler::schema::{EndpointSchema, ProjectSchema, StateSchema};
use crate::config::{ProjectConfig, SyncTool};
use crate::constants;

pub fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[derive(Debug, Clone)]
pub enum OutboundCommand {
    Text(String),
    Reject { reason: String, retryable: bool },
    Close,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionReject {
    pub reason: String,
    pub retryable: bool,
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
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub project_root: String,
    pub places: Vec<String>,
    pub compile_status: String,
    pub error_count: usize,
    pub revision: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sync: Option<SyncInfo>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncInfo {
    pub tool: SyncTool,
    pub port: u16,
}

/// Keyed by the resolved place, or None for a single-place project.
pub type ActiveSync = BTreeMap<Option<String>, SyncInfo>;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaceInfo {
    pub name: String,
    pub groups: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub place_ids: Vec<u64>,
    pub connected_sessions: Vec<StudioSession>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sync: Option<SyncInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusResponse {
    pub protocol_version: u32,
    pub project: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub project_root: String,
    pub is_multi_place: bool,
    pub places: Vec<PlaceInfo>,
    pub compile: CompileSnapshot,
    pub sessions: Vec<StudioSession>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sync: Option<SyncInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SchemaResponse {
    pub project: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub project_root: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub place: Option<String>,
    pub compile_status: String,
    pub stale: bool,
    pub error_count: usize,
    pub endpoints: Vec<EndpointSchema>,
    pub states: Vec<StateSchema>,
}

struct SessionEntry {
    connection_id: u64,
    outbound: mpsc::UnboundedSender<OutboundCommand>,
    reported_project: Option<String>,
    reported_place: Option<String>,
    session: StudioSession,
}

struct InnerState {
    project_name: String,
    project_root: String,
    project_place_ids: Vec<u64>,
    places: BTreeMap<String, (Vec<String>, Vec<u64>)>,
    place_id_to_place: BTreeMap<u64, String>,
    compile: CompileSnapshot,
    schema: ProjectSchema,
    sessions: BTreeMap<String, SessionEntry>,
    sync: ActiveSync,
}

pub struct CompanionState {
    inner: RwLock<InnerState>,
    next_conn_id: AtomicU64,
    status_tx: broadcast::Sender<()>,
}

impl CompanionState {
    pub fn new(project_root: String, config: &ProjectConfig) -> Self {
        let mut places = BTreeMap::new();
        let mut place_id_to_place = BTreeMap::new();
        for (name, cfg) in &config.places {
            for &pid in &cfg.place_ids {
                place_id_to_place.insert(pid, name.clone());
            }
            places.insert(name.clone(), (cfg.groups.clone(), cfg.place_ids.clone()));
        }
        let (status_tx, _) = broadcast::channel(constants::COMPANION_BROADCAST_CAPACITY);
        Self {
            inner: RwLock::new(InnerState {
                project_name: config.project.name.clone(),
                project_root,
                project_place_ids: config.project.place_ids.clone(),
                places,
                place_id_to_place,
                compile: CompileSnapshot::default(),
                schema: ProjectSchema::default(),
                sessions: BTreeMap::new(),
                sync: ActiveSync::new(),
            }),
            next_conn_id: AtomicU64::new(1),
            status_tx,
        }
    }

    pub fn next_connection_id(&self) -> u64 {
        self.next_conn_id.fetch_add(1, Ordering::Relaxed)
    }

    pub(super) fn subscribe_status(&self) -> broadcast::Receiver<()> {
        self.status_tx.subscribe()
    }

    pub fn update_sync(&self, sync: ActiveSync) {
        self.inner.write().expect("companion state lock").sync = sync;
        let _ = self.status_tx.send(());
    }

    pub fn update_from_compile(&self, output: &CompileOutput, sync: ActiveSync) {
        let invalid_sessions = {
            let mut inner = self.inner.write().expect("companion state lock");
            inner.sync = sync;
            inner.project_name = output.project.config.project.name.clone();
            inner.project_place_ids = output.project.config.project.place_ids.clone();
            inner.places.clear();
            inner.place_id_to_place.clear();
            for (name, cfg) in &output.project.config.places {
                for &pid in &cfg.place_ids {
                    inner.place_id_to_place.insert(pid, name.clone());
                }
                inner
                    .places
                    .insert(name.clone(), (cfg.groups.clone(), cfg.place_ids.clone()));
            }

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

            // Only Studio's attributes constrain a new resolution. A previous
            // match by PlaceId may have moved or disappeared since the last build.
            let mut invalid = Vec::new();
            let mut sessions = std::mem::take(&mut inner.sessions);
            for entry in sessions.values_mut() {
                let session = &mut entry.session;
                match validate_session_inner(
                    &inner,
                    Some(constants::COMPANION_PROTOCOL_VERSION),
                    entry.reported_project.as_deref(),
                    entry.reported_place.as_deref(),
                    session.place_id,
                ) {
                    Ok((project, place)) => {
                        session.project = project;
                        session.place = place;
                    }
                    Err(reject) => invalid.push((entry.outbound.clone(), reject)),
                }
            }
            inner.sessions = sessions;
            invalid
        };

        for (tx, reject) in invalid_sessions {
            let _ = tx.send(OutboundCommand::Reject {
                reason: reject.reason,
                retryable: reject.retryable,
            });
        }
        let _ = self.status_tx.send(());
    }

    pub fn update_compile_error(&self, message: &str) {
        {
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
        let _ = self.status_tx.send(());
    }

    /// Validates a Studio plugin `hello` / `identity` payload against this server's protocol
    /// version, project name, and optional `place_ids`, returning `(resolved_project, resolved_place)`.
    pub fn validate_and_resolve_session(
        &self,
        protocol_version: Option<u32>,
        project: Option<&str>,
        place: Option<&str>,
        place_id: i64,
    ) -> Result<(Option<String>, Option<String>), SessionReject> {
        let inner = self.inner.read().expect("companion state lock");
        validate_session_inner(&inner, protocol_version, project, place, place_id)
    }

    /// Register the identity reported by Studio using the current protocol.
    pub fn upsert_session(
        &self,
        connection_id: u64,
        outbound: mpsc::UnboundedSender<OutboundCommand>,
        session: StudioSession,
    ) -> bool {
        self.register_session(
            connection_id,
            outbound,
            Some(constants::COMPANION_PROTOCOL_VERSION),
            session,
        )
        .is_ok()
    }

    pub(super) fn register_session(
        &self,
        connection_id: u64,
        outbound: mpsc::UnboundedSender<OutboundCommand>,
        protocol_version: Option<u32>,
        mut session: StudioSession,
    ) -> Result<(), SessionReject> {
        let now = now_unix_ms();
        let replaced_outbound = {
            let mut inner = self.inner.write().expect("companion state lock");
            let reported_project = session.project.take();
            let reported_place = session.place.take();
            (session.project, session.place) = validate_session_inner(
                &inner,
                protocol_version,
                reported_project.as_deref(),
                reported_place.as_deref(),
                session.place_id,
            )?;

            let replaced = if let Some(existing) = inner.sessions.get(&session.instance_id) {
                session.connected_at_ms = existing.session.connected_at_ms;
                if existing.connection_id != connection_id {
                    Some(existing.outbound.clone())
                } else {
                    None
                }
            } else {
                if inner.sessions.len() >= constants::COMPANION_MAX_SESSIONS {
                    return Err(SessionReject {
                        reason: "too many connected Studio sessions".into(),
                        retryable: true,
                    });
                }
                session.connected_at_ms = now;
                None
            };
            session.last_seen_ms = now;
            inner.sessions.insert(
                session.instance_id.clone(),
                SessionEntry {
                    connection_id,
                    outbound,
                    reported_project,
                    reported_place,
                    session,
                },
            );
            replaced
        };
        if let Some(old_tx) = replaced_outbound {
            let _ = old_tx.send(OutboundCommand::Close);
        }
        Ok(())
    }

    /// Updates `last_seen_ms` for an active session on heartbeat `ping`.
    pub fn touch_session(&self, instance_id: &str, connection_id: u64) {
        let mut inner = self.inner.write().expect("companion state lock");
        if let Some(entry) = inner.sessions.get_mut(instance_id)
            && entry.connection_id == connection_id
        {
            entry.session.last_seen_ms = now_unix_ms();
        }
    }

    /// Sends an outbound text frame directly to a connected Studio session by `instance_id`.
    pub fn send_to_session(&self, instance_id: &str, payload: String) -> bool {
        let inner = self.inner.read().expect("companion state lock");
        inner
            .sessions
            .get(instance_id)
            .is_some_and(|entry| entry.outbound.send(OutboundCommand::Text(payload)).is_ok())
    }

    /// Removes `instance_id` only if it is still owned by `connection_id`, so an old closing
    /// WebSocket can never delete a newer reconnected session that reused the same `instance_id`.
    pub fn remove_session(&self, instance_id: &str, connection_id: u64) {
        let mut inner = self.inner.write().expect("companion state lock");
        if inner
            .sessions
            .get(instance_id)
            .is_some_and(|entry| entry.connection_id == connection_id)
        {
            inner.sessions.remove(instance_id);
        }
    }

    pub fn ping_response(&self) -> PingResponse {
        let inner = self.inner.read().expect("companion state lock");
        build_ping_response(&inner, &None)
    }

    pub(super) fn session_status(&self, instance_id: &str) -> (PingResponse, Option<String>) {
        let inner = self.inner.read().expect("companion state lock");
        let place = inner
            .sessions
            .get(instance_id)
            .and_then(|s| s.session.place.clone());
        (build_ping_response(&inner, &place), place)
    }

    pub fn status_response(&self) -> StatusResponse {
        let inner = self.inner.read().expect("companion state lock");
        let sessions: Vec<StudioSession> = inner
            .sessions
            .values()
            .map(|entry| entry.session.clone())
            .collect();
        let is_multi_place = !inner.places.is_empty();

        let places = inner
            .places
            .iter()
            .map(|(name, (groups, place_ids))| {
                let connected_sessions = sessions
                    .iter()
                    .filter(|s| s.place.as_deref() == Some(name.as_str()))
                    .cloned()
                    .collect();
                PlaceInfo {
                    name: name.clone(),
                    groups: groups.clone(),
                    place_ids: place_ids.clone(),
                    sync: inner.sync.get(&Some(name.clone())).copied(),
                    connected_sessions,
                }
            })
            .collect();

        StatusResponse {
            protocol_version: constants::COMPANION_PROTOCOL_VERSION,
            project: inner.project_name.clone(),
            project_root: inner.project_root.clone(),
            is_multi_place,
            places,
            compile: inner.compile.clone(),
            sessions,
            sync: inner.sync.get(&None).copied(),
        }
    }

    pub fn schema_response(&self, place: Option<&str>) -> Result<SchemaResponse, String> {
        let inner = self.inner.read().expect("companion state lock");
        if let Some(target_place) = place {
            if inner.places.is_empty() {
                return Err(format!(
                    "project `{}` is single-place and does not declare place `{target_place}`",
                    inner.project_name
                ));
            }
            if !inner.places.contains_key(target_place) {
                return Err(format!(
                    "unknown place `{target_place}` (declared places: {})",
                    inner.places.keys().cloned().collect::<Vec<_>>().join(", ")
                ));
            }
        }
        let filtered = inner.schema.filtered_for_place(place);
        Ok(SchemaResponse {
            project: inner.project_name.clone(),
            project_root: inner.project_root.clone(),
            place: place.map(ToString::to_string),
            compile_status: inner.compile.status.clone(),
            stale: inner.compile.error_count > 0,
            error_count: inner.compile.error_count,
            endpoints: filtered.endpoints,
            states: filtered.states,
        })
    }
}

fn build_ping_response(inner: &InnerState, place: &Option<String>) -> PingResponse {
    PingResponse {
        protocol_version: constants::COMPANION_PROTOCOL_VERSION,
        project: inner.project_name.clone(),
        project_root: inner.project_root.clone(),
        places: inner.places.keys().cloned().collect(),
        compile_status: inner.compile.status.clone(),
        error_count: inner.compile.error_count,
        revision: inner.compile.revision,
        sync: inner.sync.get(place).copied(),
    }
}

fn validate_session_inner(
    inner: &InnerState,
    protocol_version: Option<u32>,
    project: Option<&str>,
    place: Option<&str>,
    place_id: i64,
) -> Result<(Option<String>, Option<String>), SessionReject> {
    if protocol_version != Some(constants::COMPANION_PROTOCOL_VERSION) {
        return Err(SessionReject {
            reason: format!(
                "protocol version mismatch (server expects v{}, plugin sent {}); run `rogrid plugin install` to update",
                constants::COMPANION_PROTOCOL_VERSION,
                protocol_version
                    .map(|v| format!("v{v}"))
                    .unwrap_or_else(|| "none".to_string())
            ),
            retryable: false,
        });
    }

    let is_multi_place = !inner.places.is_empty();
    let synced_project = project.filter(|s| !s.is_empty());
    let synced_place = place.filter(|s| !s.is_empty());

    if let Some(proj) = synced_project
        && proj != inner.project_name
    {
        return Err(SessionReject {
            reason: format!(
                "Studio window belongs to RoGrid project `{proj}`, but this dev server is for `{}`",
                inner.project_name
            ),
            retryable: false,
        });
    }

    let has_place_ids = !inner.project_place_ids.is_empty() || !inner.place_id_to_place.is_empty();
    if has_place_ids && place_id > 0 {
        let pid = place_id as u64;
        if is_multi_place {
            let Some(matched_place) = inner.place_id_to_place.get(&pid) else {
                return Err(SessionReject {
                    reason: format!(
                        "PlaceId {pid} is not listed in any `[places.<name>].place_ids` for project `{}`",
                        inner.project_name
                    ),
                    retryable: false,
                });
            };
            if let Some(synced) = synced_place
                && synced != matched_place
            {
                return Err(SessionReject {
                    reason: format!(
                        "PlaceId {pid} belongs to place `{matched_place}`, but synced scripts are from place `{synced}`"
                    ),
                    retryable: false,
                });
            }
            return Ok((
                Some(inner.project_name.clone()),
                Some(matched_place.clone()),
            ));
        }

        if !inner.project_place_ids.contains(&pid) {
            return Err(SessionReject {
                reason: format!(
                    "PlaceId {pid} is not listed in `project.place_ids` for project `{}`",
                    inner.project_name
                ),
                retryable: false,
            });
        }
        return Ok((Some(inner.project_name.clone()), None));
    }

    if !is_multi_place && let Some(p) = synced_place {
        return Err(SessionReject {
            reason: format!(
                "project `{}` is single-place and does not declare place `{p}`",
                inner.project_name
            ),
            retryable: false,
        });
    }

    if is_multi_place
        && let Some(p) = synced_place
        && !inner.places.contains_key(p)
    {
        return Err(SessionReject {
            reason: format!(
                "unknown place `{p}` for RoGrid project `{}`",
                inner.project_name
            ),
            retryable: false,
        });
    }

    Ok((
        synced_project.map(ToString::to_string),
        synced_place.map(ToString::to_string),
    ))
}
