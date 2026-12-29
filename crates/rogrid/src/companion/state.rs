use std::collections::BTreeMap;
use std::sync::RwLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tokio::sync::{broadcast, mpsc};

use super::telemetry::*;
use crate::compiler::CompileOutput;
use crate::compiler::diagnostics::{Diagnostic, Severity};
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
    pub build: Option<String>,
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
    pub last_good_revision: Option<u64>,
    pub last_good_build: Option<String>,
    pub project_place_ids: Vec<u64>,
    pub live: Vec<RunSummary>,
    pub conflicting_owners: usize,
    pub protocol_version: u32,
    pub project: String,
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
    pub protocol_version: u32,
    pub revision: u64,
    pub last_good_revision: Option<u64>,
    pub has_successful_build: bool,
    pub project: String,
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
    binding: Option<String>,
    connection_id: u64,
    outbound: mpsc::UnboundedSender<OutboundCommand>,
    reported_project: Option<String>,
    reported_place: Option<String>,
    session: StudioSession,
}

struct InnerState {
    live: TelemetryStore,
    last_good: Option<u64>,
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
                live: TelemetryStore::default(),
                last_good: None,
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
            let changed = inner.project_name != output.project.config.project.name;
            if changed {
                inner.schema = ProjectSchema::default();
                inner.last_good = None;
            }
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

            let diagnostics: Vec<_> = output
                .diagnostics
                .items()
                .iter()
                .map(DiagnosticEntry::from_diagnostic)
                .collect();
            let error_count = diagnostics.iter().filter(|d| d.severity == "error").count();
            let warning_count = diagnostics.len() - error_count;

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
                inner.last_good = Some(next_rev);
            }

            inner.live.update(output, next_rev, changed);
            // Only Studio's attributes constrain a new resolution. A previous
            // match by PlaceId may have moved or disappeared since the last build.
            let mut invalid = Vec::new();
            let mut sessions = std::mem::take(&mut inner.sessions);
            sessions.retain(|_, entry| {
                let session = &mut entry.session;
                match validate_session_inner(
                    &inner,
                    Some(constants::COMPANION_PROTOCOL_VERSION),
                    entry.reported_project.as_deref(),
                    entry.reported_place.as_deref(),
                    session.place_id,
                ) {
                    Ok((project, place)) => {
                        if session.place != place || changed {
                            inner.live.detach(entry.connection_id);
                            entry.binding = None;
                        }
                        session.project = project;
                        session.place = place;
                        true
                    }
                    Err(reject) => {
                        inner.live.detach(entry.connection_id);
                        invalid.push((entry.outbound.clone(), reject));
                        false
                    }
                }
            });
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

    pub(super) fn register_session(
        &self,
        connection_id: u64,
        outbound: mpsc::UnboundedSender<OutboundCommand>,
        protocol_version: Option<u32>,
        mut session: StudioSession,
        identity: bool,
    ) -> Result<(), SessionReject> {
        let now = now_unix_ms();
        let replaced_outbound = {
            let mut inner = self.inner.write().expect("companion state lock");
            if identity
                && !inner
                    .sessions
                    .get(&session.instance_id)
                    .is_some_and(|entry| entry.connection_id == connection_id)
            {
                return Err(SessionReject {
                    reason: "Studio connection expired.".into(),
                    retryable: true,
                });
            }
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
            if let Some(old) = inner.sessions.get(&session.instance_id) {
                let conn = old.connection_id;
                if conn > connection_id {
                    return Err(SessionReject {
                        reason: "Replaced Studio connection.".into(),
                        retryable: false,
                    });
                }
                inner.live.detach(conn);
            }
            session.last_seen_ms = now;
            inner.sessions.insert(
                session.instance_id.clone(),
                SessionEntry {
                    binding: None,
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
            inner.live.detach(connection_id);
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
                    place_ids: sorted(place_ids),
                    sync: inner.sync.get(&Some(name.clone())).copied(),
                    connected_sessions,
                }
            })
            .collect();

        StatusResponse {
            protocol_version: constants::COMPANION_PROTOCOL_VERSION,
            project: inner.project_name.clone(),
            project_root: inner.project_root.clone(),
            last_good_revision: inner.last_good,
            last_good_build: inner.live.latest().map(str::to_owned),
            project_place_ids: sorted(&inner.project_place_ids),
            live: inner
                .live
                .summaries()
                .into_iter()
                .map(|mut run| {
                    run.awaiting_recorder = inner.sessions.values().any(|entry| {
                        entry.session.place == run.place
                            && entry.session.mode == "play_server"
                            && entry.binding.is_none()
                            && !inner.live.conflicts.contains(&entry.connection_id)
                    });
                    run
                })
                .collect(),
            conflicting_owners: inner.live.conflicts.len(),
            is_multi_place,
            places,
            compile: inner.compile.clone(),
            sessions,
            sync: inner.sync.get(&None).copied(),
        }
    }

    pub fn schema_response(&self, q: &SchemaQuery) -> Result<SchemaResponse, String> {
        let inner = self.inner.read().expect("companion state lock");
        let place = q.place.as_deref();
        validate_declared_place(place, inner.places.keys())?;
        let filtered = inner.schema.filter(place, q.search.as_deref());
        Ok(SchemaResponse {
            protocol_version: constants::COMPANION_PROTOCOL_VERSION,
            revision: inner.compile.revision,
            last_good_revision: inner.last_good,
            has_successful_build: inner.last_good.is_some(),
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

fn sorted(ids: &[u64]) -> Vec<u64> {
    let mut ids = ids.to_vec();
    ids.sort_unstable();
    ids
}
impl DiagnosticEntry {
    pub fn from_diagnostic(d: &Diagnostic) -> Self {
        Self {
            severity: match d.severity {
                Severity::Error => "error",
                Severity::Warning => "warning",
            }
            .into(),
            code: d.code.clone(),
            message: d.message.clone(),
            file: d.file.as_deref().map(display_forward_slashes),
            line: d.span.map(|s| s.begin.line + 1),
            column: d.span.map(|s| s.begin.column + 1),
        }
    }
}
impl InnerState {
    fn accepted(&self, id: &str, conn: u64) -> Result<&SessionEntry, String> {
        self.sessions
            .get(id)
            .filter(|e| {
                e.connection_id == conn
                    && e.session.mode == "play_server"
                    && e.reported_project.as_deref() == Some(&self.project_name)
                    && (self.places.is_empty() || e.session.place.is_some())
            })
            .ok_or_else(|| "Live data requires a synced Play server.".into())
    }
}
impl CompanionState {
    pub(super) fn live_open(&self, id: &str, conn: u64, open: Open) -> Result<Ack, String> {
        let mut inner = self.inner.write().expect("companion state lock");
        let place = inner.accepted(id, conn)?.session.place.clone();
        let run = open.run_id.clone();
        let ack = inner.live.open(place, conn, open)?;
        inner.sessions.get_mut(id).unwrap().binding = ack.ready().then_some(run);
        Ok(ack)
    }
    pub(super) fn live_batch(&self, id: &str, conn: u64, mut batch: Batch) -> Result<Ack, String> {
        if !batch.prepare() {
            return Err("Invalid live batch.".into());
        }
        let mut inner = self.inner.write().expect("companion state lock");
        let entry = inner.accepted(id, conn)?;
        if entry.binding.as_deref() != Some(&batch.run_id) {
            return Err("Open a Play run first.".into());
        }
        let place = entry.session.place.clone();
        inner.live.commit(&place, conn, batch)
    }
    fn live_response<T: Serialize>(
        &self,
        place: Option<&str>,
        id: Option<u64>,
        read: impl FnOnce(&Run, u64, u64, usize) -> Result<T, String>,
    ) -> Result<LiveResponse<T>, String> {
        let inner = self.inner.read().expect("companion state lock");
        let place = inner
            .live
            .select(place, id, inner.places.keys().cloned().collect())?;
        let waiting = inner.sessions.values().any(|e| {
            e.session.place == place
                && e.session.mode == "play_server"
                && e.binding.is_none()
                && !inner.live.conflicts.contains(&e.connection_id)
        });
        let snapshot = inner.live.read(&place, id);
        let mut response = LiveResponse {
            protocol_version: constants::COMPANION_PROTOCOL_VERSION,
            project_root: inner.project_root.clone(),
            project: inner.project_name.clone(),
            place,
            revision: inner.compile.revision,
            compile_status: inner.compile.status.clone(),
            last_good_revision: inner.last_good,
            phase: if waiting { "awaiting" } else { "never" }.into(),
            run: None,
            data: None,
        };
        drop(inner);
        if let Some((run, summary, base, last)) = snapshot
            && (!waiting || summary.phase == "playing" || id.is_some())
        {
            response.phase = summary.phase.clone();
            response.run = Some(summary);
            // The usual page allowance reserves room for run metadata. A
            // large roster can need more space, so measure the outer object.
            let overhead = cost(&response) + r#","data":"#.len();
            let budget = constants::LIVE_PAGE_BYTES
                .min(constants::COMPANION_MAX_BODY_BYTES.saturating_sub(overhead));
            let page = read(&run, base, last, budget)?;
            if cost(&page) > budget {
                return Err("Play metadata exceeds the Companion HTTP body size.".into());
            }
            response.data = Some(page);
        }
        Ok(response)
    }
    pub fn activity(&self, q: &ActivityQuery) -> Result<LiveResponse<ActivityPage>, String> {
        q.validate()?;
        self.live_response(q.place.as_deref(), q.event_id, |r, b, l, budget| {
            r.activity(q, b, l, budget)
        })
    }
    pub fn state_page(&self, q: &StateQuery) -> Result<LiveResponse<StatePage>, String> {
        q.validate()?;
        self.live_response(q.place.as_deref(), None, |r, _, _, budget| {
            r.state_page(q, budget)
        })
    }
}
