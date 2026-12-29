//! Typed, bounded Play telemetry. Gameplay never waits for a reader.
mod activity;
mod memory;
mod mirrors;
mod query;
mod snapshot;
mod text;
mod wire;
use crate::compiler::{CompileOutput, DevMetadata, ProjectSchema, schema::wire_id};
use crate::constants::*;
pub use activity::*;
use memory::Heap;
pub use query::*;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
pub use snapshot::*;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;
pub(crate) use text::*;
pub use wire::*;

pub(super) fn cost<T: Serialize>(v: &T) -> usize {
    serde_json::to_vec(v).map_or(usize::MAX, |v| v.len())
}
type Place = Option<String>;
struct Build {
    bytes: usize,
    revision: u64,
    dev: DevMetadata,
    schema: ProjectSchema,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveResponse<T> {
    pub protocol_version: u32,
    pub project_root: String,
    pub project: String,
    pub place: Place,
    pub revision: u64,
    pub compile_status: String,
    pub last_good_revision: Option<u64>,
    pub phase: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run: Option<RunSummary>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<T>,
}
#[derive(Default, Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Totals {
    pub remotes: u64,
    pub state: u64,
    pub logs: u64,
    pub problem_occurrences: u64,
    pub evicted_events: u64,
    pub evicted_groups: u64,
}
#[derive(Default, Clone, Debug, Serialize, Deserialize)]
pub struct Problems {
    pub errors: usize,
    pub rejected: usize,
    pub blocked: usize,
    pub warnings: usize,
}
#[derive(Default, Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunSummary {
    pub place: Place,
    pub run_id: String,
    pub phase: String,
    pub at_ms: u64,
    pub players: Vec<Player>,
    pub players_partial: bool,
    pub build: String,
    pub build_revision: Option<u64>,
    pub build_mixed: bool,
    pub freshness: String,
    pub newest_id: Option<u64>,
    pub evicted_through: Option<u64>,
    pub totals: Totals,
    pub problems: Problems,
    pub dropped: Drops,
    pub missing_batches: u64,
    pub partial_state: bool,
    pub final_seen: bool,
    #[serde(default)]
    pub awaiting_recorder: bool,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Ack {
    #[serde(rename = "type")]
    kind: &'static str,
    run_id: String,
    through_seq: u64,
    need_snapshot: bool,
}
impl Ack {
    pub(super) fn ready(&self) -> bool {
        self.kind == "live_ready"
    }
}
#[derive(Clone)]
struct BeforeLeave {
    roster_bytes: usize,
    at_ms: u64,
    players: Vec<Player>,
    players_partial: bool,
    state: Arc<Image>,
}

#[derive(Default)]
pub(super) struct Run {
    info: RunSummary,
    owner: Option<u64>,
    seq: u64,
    boundary: u64,
    mapping: Option<Arc<Build>>,
    events: BTreeMap<u64, Arc<Occurrence>>,
    pins: BTreeMap<Arc<str>, Group>,
    pin_ids: BTreeMap<u64, Arc<str>>,
    event_bytes: usize,
    pin_bytes: usize,
    state: Arc<Image>,
    before_leave: Option<BeforeLeave>,
    staging: Option<(u64, Arc<Image>)>,
    needs_snapshot: bool,
    mirrors: mirrors::Mirrors,
    roster_bytes: usize,
}
impl Run {
    // Queries run outside the store lock. Share retained payloads and leave
    // the ingestion-only mirror indexes and undo chains behind.
    fn for_query(&self) -> Self {
        Self {
            info: self.info.clone(),
            boundary: self.boundary,
            mapping: self.mapping.clone(),
            events: self.events.clone(),
            pins: self.pins.clone(),
            pin_ids: self.pin_ids.clone(),
            state: self.state.clone(),
            before_leave: self.before_leave.clone(),
            staging: self.staging.clone(),
            needs_snapshot: self.needs_snapshot,
            ..Default::default()
        }
    }
    fn ack(&self, kind: &'static str) -> Ack {
        Ack {
            kind,
            run_id: self.info.run_id.clone(),
            through_seq: self.seq,
            need_snapshot: self.needs_snapshot && !self.info.final_seen,
        }
    }
    fn summary(&self, latest: Option<&str>) -> RunSummary {
        let mut s = self.info.clone();
        s.build_revision = self.mapping.as_ref().map(|b| b.revision);
        s.freshness = match latest {
            None => "unknown",
            Some(token) if token == s.build && !s.build_mixed => "latest",
            _ => "outdated",
        }
        .into();
        s.phase = if s.final_seen {
            "stopped"
        } else if self.owner.is_some() {
            "playing"
        } else {
            "disconnected"
        }
        .into();
        s.partial_state = self.needs_snapshot || self.staging.is_some() || self.state.incomplete();
        for g in self.pins.values() {
            match g.latest.class.as_str() {
                "WARNING" => s.problems.warnings += 1,
                "BLOCKED" => s.problems.blocked += 1,
                "REJECTED" => s.problems.rejected += 1,
                _ => s.problems.errors += 1,
            }
        }
        s
    }
    fn schema(&self) -> Option<&ProjectSchema> {
        self.mapping.as_ref().map(|b| &b.schema)
    }
    fn ingest(&mut self, b: Batch, last: &mut u64) -> Result<(), String> {
        if self.info.run_id != b.run_id || self.info.build != b.build {
            return Err("Wrong live binding.".into());
        }
        if b.seq <= self.seq {
            return Ok(());
        }
        if self.info.final_seen || b.at_ms < self.info.at_ms {
            return Err("Run already closed or clock went backwards.".into());
        }
        if b.seq > self.seq + 1 || b.dropped.state > self.info.dropped.state {
            self.info.missing_batches += b.seq - self.seq - 1;
            self.staging = None;
            self.needs_snapshot = true;
        }
        if !b.players.is_empty()
            || self
                .before_leave
                .as_ref()
                .is_some_and(|saved| b.at_ms - saved.at_ms > LIVE_STOP_ROSTER_GRACE_MS)
        {
            self.before_leave = None;
        }
        if b.players.is_empty() && !self.info.players.is_empty() {
            self.before_leave = Some(BeforeLeave {
                roster_bytes: self.roster_bytes,
                at_ms: b.at_ms,
                players: self.info.players.clone(),
                players_partial: self.info.players_partial,
                state: self.state.clone(),
            });
        }
        self.seq = b.seq;
        self.info.at_ms = b.at_ms;
        self.roster_bytes = b.players.heap();
        self.info.players = b.players;
        self.info.players_partial = b.players_partial;
        self.info.dropped.merge(b.dropped);
        for record in b.records {
            let time = record.at_ms;
            match record.data {
                Data::Remote(m) => self.observe(time, Event::Remote(m), last)?,
                Data::Log(l) => self.observe(time, Event::Log(l), last)?,
                Data::SnapshotBegin { snapshot } => self.staging = Some((snapshot, Arc::default())),
                Data::SnapshotEnd {
                    snapshot,
                    partial: aborted,
                } => {
                    // Only transport loss or a failed insertion invalidates the
                    // checkpoint. Individual stores can still report partial data.
                    if let Some((id, mut image)) = self.staging.take()
                        && id == snapshot
                        && !aborted
                        && !image.partial
                    {
                        Arc::make_mut(&mut image).shared_bytes = 0;
                        self.state = image;
                        self.needs_snapshot = false;
                    } else {
                        self.needs_snapshot = true;
                    }
                }
                Data::Store(store) => {
                    let available = self.image_budget(store.snapshot);
                    if let Some(image) = self.image(store.snapshot) {
                        image.store(store, available);
                    }
                }
                Data::Row(row) => self.apply_row(row, time, last)?,
            }
        }
        self.mirrors.expire(b.at_ms);
        self.trim_history();
        self.info.final_seen = b.terminal;
        if b.terminal {
            self.owner = None;
        }
        Ok(())
    }
}

pub(super) struct TelemetryStore {
    runs: BTreeMap<Place, Run>,
    history: VecDeque<Arc<Build>>,
    previous: BTreeMap<Place, Run>,
    base: u64,
    last: u64,
    pub conflicts: BTreeSet<u64>,
}
impl Default for TelemetryStore {
    fn default() -> Self {
        let base = getrandom::u64().unwrap_or_default() & ((1 << LIVE_ID_BASE_BITS) - 1);
        Self {
            runs: Default::default(),
            history: Default::default(),
            previous: Default::default(),
            base,
            last: base,
            conflicts: Default::default(),
        }
    }
}
impl TelemetryStore {
    pub fn latest(&self) -> Option<&str> {
        self.history.back().map(|b| b.dev.build.as_str())
    }
    pub fn summaries(&self) -> Vec<RunSummary> {
        self.runs
            .values()
            .map(|r| r.summary(self.latest()))
            .collect()
    }
    pub fn update(&mut self, out: &CompileOutput, revision: u64, changed: bool) {
        if changed {
            self.runs.clear();
            self.previous.clear();
            self.history.clear();
            self.conflicts.clear();
        }
        let config = &out.project.config;
        self.runs.retain(|p, _| {
            p.as_ref().map_or_else(
                || !config.is_multi_place(),
                |p| config.places.contains_key(p),
            )
        });
        self.previous.retain(|p, _| self.runs.contains_key(p));
        if let Some(dev) = &out.dev {
            let build = Arc::new(Build {
                bytes: cost(&out.schema)
                    + dev
                        .sources
                        .values()
                        .flatten()
                        .map(|source| {
                            source.file.len()
                                + source.segments.iter().map(String::len).sum::<usize>()
                                + size_of_val(source)
                        })
                        .sum::<usize>(),
                revision,
                dev: dev.clone(),
                schema: out.schema.clone(),
            });
            self.history.retain(|b| b.dev.build != dev.build);
            self.history.push_back(build.clone());
            // Bound cached mappings by memory, never by number of rebuilds.
            // Retained runs also own their exact mappings independently.
            let mut used = self.history.iter().map(|b| b.bytes).sum::<usize>();
            while used > LIVE_RUN_MEMORY_BYTES && self.history.len() > 1 {
                used -= self.history.pop_front().unwrap().bytes;
            }
            for run in self.runs.values_mut().chain(self.previous.values_mut()) {
                if !run.info.build_mixed && run.info.build == dev.build {
                    run.mapping = Some(build.clone());
                }
            }
        }
    }
    pub fn detach(&mut self, conn: u64) {
        self.conflicts.remove(&conn);
        for run in self.runs.values_mut().filter(|r| r.owner == Some(conn)) {
            run.owner = None;
        }
    }
    pub fn open(&mut self, place: Place, conn: u64, open: Open) -> Result<Ack, String> {
        if !valid_build(&open.build)
            || !valid_guid(&open.run_id)
            || self.previous.values().any(|r| r.info.run_id == open.run_id)
            || self
                .runs
                .iter()
                .any(|(p, r)| p != &place && r.info.run_id == open.run_id)
        {
            return Err("Invalid or expired Play run.".into());
        }
        self.conflicts.remove(&conn);
        if let Some(run) = self.runs.get_mut(&place) {
            if run.owner.is_some_and(|id| id != conn) {
                self.conflicts.insert(conn);
                return Ok(Ack {
                    kind: "live_conflict",
                    run_id: open.run_id,
                    through_seq: 0,
                    need_snapshot: false,
                });
            }
            if run.info.run_id == open.run_id {
                if run.info.build != open.build || run.info.build_mixed != open.build_mixed {
                    return Err("Play build changed.".into());
                }
                if !run.info.final_seen {
                    run.owner = Some(conn);
                }
                return Ok(run.ack("live_ready"));
            }
            if run.owner.is_some() {
                return Err("A Play run is already bound.".into());
            }
            let previous = self.runs.remove(&place).unwrap();
            self.previous.insert(place.clone(), previous);
        }
        let mapping = self
            .history
            .iter()
            .find(|b| !open.build_mixed && b.dev.build == open.build)
            .cloned();
        let info = RunSummary {
            place: place.clone(),
            run_id: open.run_id,
            build: open.build,
            build_mixed: open.build_mixed,
            ..Default::default()
        };
        let run = Run {
            info,
            owner: Some(conn),
            boundary: self.last,
            needs_snapshot: true,
            mapping,
            ..Default::default()
        };
        let ack = run.ack("live_ready");
        self.runs.insert(place, run);
        Ok(ack)
    }
    pub fn commit(&mut self, place: &Place, conn: u64, batch: Batch) -> Result<Ack, String> {
        let run = self.runs.get_mut(place).ok_or("Open a Play run first.")?;
        if run.owner != Some(conn) && !run.info.final_seen {
            return Err("Play connection expired.".into());
        }
        run.ingest(batch, &mut self.last)?;
        Ok(run.ack("live_ack"))
    }
    pub fn select(
        &self,
        place: Option<&str>,
        id: Option<u64>,
        places: Vec<String>,
    ) -> Result<Place, String> {
        validate_declared_place(place, places.iter())?;
        if let Some(id) = id {
            let selected = self.runs.iter().chain(&self.previous).find(|(p, run)| {
                place.is_none_or(|name| p.as_deref() == Some(name)) && run.find(id).is_some()
            });
            return match selected {
                Some((p, _)) => Ok(p.clone()),
                None if id <= self.base || id > self.last => Err(format!(
                    "Unknown event #{id}. Read rogrid_activity for available events."
                )),
                None => Err(format!(
                    "Event #{id} is no longer retained. Read rogrid_activity for available events."
                )),
            };
        }
        if let Some(place) = place {
            return Ok(Some(place.to_string()));
        }
        if places.is_empty() {
            return Ok(None);
        }
        let mut active = self
            .runs
            .iter()
            .filter(|(_, r)| r.owner.is_some())
            .filter_map(|(p, _)| p.clone())
            .collect::<Vec<_>>();
        if active.is_empty() {
            active = self.runs.keys().flatten().cloned().collect();
        }
        if active.is_empty() {
            if places.len() == 1 {
                return Ok(places.into_iter().next());
            }
            return Err(format!(
                "No places have Play data yet. Set place to {}.",
                places.join(" or ")
            ));
        }
        if active.len() == 1 {
            return Ok(active.pop());
        }
        Err(format!(
            "Several places have Play data. Set place to {}.",
            active.join(" or ")
        ))
    }
    pub fn read(&self, place: &Place, id: Option<u64>) -> Option<(Run, RunSummary, u64, u64)> {
        self.runs
            .get(place)
            .filter(|r| id.is_none_or(|id| r.find(id).is_some()))
            .or_else(|| {
                self.previous
                    .get(place)
                    .filter(|r| id.is_some_and(|id| r.find(id).is_some()))
            })
            .map(|r| {
                (
                    r.for_query(),
                    r.summary(self.latest()),
                    self.base,
                    self.last,
                )
            })
    }
}

#[cfg(test)]
mod tests;
