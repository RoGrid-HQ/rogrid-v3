use super::*;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Location {
    pub file: String,
    pub line: usize,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Event {
    Remote(Box<Remote>),
    Log(Log),
    State(Change),
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Occurrence {
    pub id: u64,
    pub at_ms: u64,
    pub category: String,
    pub class: String,
    pub record: Event,
    pub location: Option<Location>,
    pub declaration: Option<Location>,
    pub frames: Vec<Location>,
    pub caller: Option<Location>,
    pub partial: bool,
    #[serde(skip)]
    pub(super) bytes: usize,
    #[cfg(test)]
    #[serde(skip)]
    pub(super) clone_guard: Option<super::tests::NoClone>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActivityRow {
    pub kind: String,
    pub latest: Arc<Occurrence>,
    pub count: u64,
    pub first_at_ms: u64,
    pub window_ms: Option<u64>,
}
// Keep the full payload in the run until grouping, row and byte limits
// have all been applied. This has the same wire envelope as ActivityRow.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SelectedRow<'a> {
    kind: &'static str,
    latest: &'a Arc<Occurrence>,
    count: u64,
    first_at_ms: u64,
    window_ms: Option<u64>,
}
impl SelectedRow<'_> {
    fn into_owned(self) -> ActivityRow {
        ActivityRow {
            kind: self.kind.into(),
            latest: self.latest.clone(),
            count: self.count,
            first_at_ms: self.first_at_ms,
            window_ms: self.window_ms,
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ActivityPage {
    pub show: String,
    pub rows: Vec<ActivityRow>,
    pub matched: usize,
    pub more: bool,
    pub gap: bool,
    pub new_run: bool,
    pub through_id: Option<u64>,
    pub detail: Option<Arc<Occurrence>>,
    pub matched_is_lower_bound: bool,
    // A folded cursor row can stand for many contributors. Share them
    // with history through serialization, even when the row limit is one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub candidates: Vec<Arc<Occurrence>>,
    pub names: BTreeMap<String, String>,
}
#[derive(Clone)]
pub(super) struct Group {
    pub latest: Arc<Occurrence>,
    first: u64,
    count: u64,
}
fn parse_frame(line: &str) -> Option<Frame> {
    let s = line.trim();
    let (source, tail) = if let Some(s) = s.strip_prefix("Script '") {
        s.split_once("', Line ")?
    } else {
        s.split_once(", line ").or_else(|| s.split_once(':'))?
    };
    let n = tail.bytes().take_while(u8::is_ascii_digit).count();
    let line = tail[..n].parse().ok()?;
    Some(Frame {
        source: source.into(),
        line,
    })
}
pub(crate) fn bare(text: &str) -> &str {
    let Some((_, tail)) = text.split_once(':') else {
        return text;
    };
    if let Some((n, reason)) = tail.split_once(':')
        && n.parse::<usize>().is_ok()
    {
        return reason.trim_start();
    }
    text
}
impl Occurrence {
    fn fingerprint(&self) -> String {
        let key = match &self.record {
            Event::Remote(r) => json!([
                r.wire,
                r.direction,
                r.actor,
                r.check_index,
                r.reason.as_deref().map(bare)
            ]),
            Event::Log(l) => json!([l.side, l.player, bare(&l.message)]),
            Event::State(c) => json!(c.path),
        };
        json!([self.class, self.location, key])
            .to_string()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    }
    fn busy(&self) -> Option<(String, u64)> {
        match &self.record {
            Event::Remote(r) if r.outcome == "ok" => Some((
                json!([r.wire, r.direction, r.actor, r.target, r.unreliable]).to_string(),
                r.count,
            )),
            Event::State(c)
                if c.op == "edit"
                    && c.before.as_ref().is_some_and(|v| !v.is_object())
                    && c.after.as_ref().is_some_and(|v| !v.is_object()) =>
            {
                Some((json!([c.wire, c.key, c.path]).to_string(), 1))
            }
            _ => None,
        }
    }
    pub fn wire(&self) -> Option<&str> {
        match &self.record {
            Event::Remote(r) => Some(&r.wire),
            Event::State(c) => Some(&c.wire),
            _ => None,
        }
    }
    fn matches(&self, text: &str) -> bool {
        let mut fields = Vec::new();
        if let Some(w) = self.wire() {
            fields.push(w.to_owned());
            fields.push(w.replace(':', "."));
        }
        for loc in self
            .location
            .iter()
            .chain(&self.declaration)
            .chain(&self.caller)
            .chain(&self.frames)
        {
            fields.push(loc.file.clone());
        }
        match &self.record {
            Event::Remote(r) => {
                fields.extend(r.actor.iter().map(|p| p.name.clone()));
                fields.extend(r.reason.clone());
                if let Some(t) = &r.target {
                    fields.extend(t.players.iter().map(|p| p.name.clone()));
                }
                for a in &r.args {
                    fields.push(a.name.clone());
                    fields.push(searchable_value(&a.value));
                }
                if let Some(v) = &r.returns {
                    fields.extend(v.iter().map(searchable_value));
                }
            }
            Event::Log(l) => {
                fields.push(l.message.clone());
                fields.extend(l.player.iter().map(|p| p.name.clone()));
            }
            Event::State(c) => {
                fields.push(c.path.clone());
                fields.push(format!("{}{}", c.wire.replace(':', "."), c.path));
                fields.push(format!("{}{}", c.wire, c.path));
                if let Key::Team { name, .. } = &c.key {
                    fields.push(name.clone());
                }
                fields.extend(
                    c.viewers_before
                        .iter()
                        .chain(&c.viewers_after)
                        .map(|p| p.name.clone()),
                );
                fields.extend(c.before.iter().chain(&c.after).map(searchable_value));
            }
        }
        fields.iter().any(|f| f.to_lowercase().contains(text))
    }
}
impl Run {
    fn map(&self, f: &Frame) -> Option<Location> {
        let index = self.mapping.as_ref()?.dev.sources.get(&self.info.place)?;
        let mut name = f
            .source
            .strip_prefix("game.")
            .unwrap_or(&f.source)
            .to_owned();
        if let Some(rest) = name
            .strip_prefix("Players.")
            .and_then(|s| s.split_once('.'))
            .and_then(|(_, s)| s.strip_prefix("PlayerScripts."))
        {
            name = format!("StarterPlayer.StarterPlayerScripts.{rest}");
        }
        let mut found = index.iter().filter(|e| e.segments.join(".") == name);
        let source = found.next()?;
        if found.next().is_some() || !(1..=source.lines).contains(&f.line) {
            return None;
        }
        Some(Location {
            file: source.file.clone(),
            line: f.line,
        })
    }
    pub(super) fn find(&self, id: u64) -> Option<&Arc<Occurrence>> {
        self.events
            .get(&id)
            .or_else(|| Some(&self.pins.get(self.pin_ids.get(&id)?)?.latest))
    }
    pub(super) fn replace(&mut self, old: &Occurrence, caller: Location) {
        let mut updated = old.clone();
        updated.caller = Some(caller);
        updated.bytes = updated.retained_bytes(self.pin_ids.get(&old.id).map(AsRef::as_ref));
        let updated = Arc::new(updated);
        if let Some(slot) = self.events.get_mut(&old.id) {
            self.event_bytes = self.event_bytes - old.bytes + updated.bytes;
            *slot = updated.clone();
        }
        if let Some(key) = self.pin_ids.get(&old.id)
            && let Some(pin) = self.pins.get_mut(key)
        {
            if self.info.evicted_through.is_some_and(|id| old.id <= id) {
                self.pin_bytes = self.pin_bytes - old.bytes + updated.bytes;
            }
            pin.latest = updated;
        }
        self.trim_history();
    }
    pub(super) fn unmirror(&mut self, old: &Occurrence, previous: Option<Arc<Occurrence>>) {
        if self.events.remove(&old.id).is_some() {
            self.event_bytes -= old.bytes;
        }
        self.info.totals.logs -= 1;
        self.info.totals.problem_occurrences -= 1;
        let key = old.fingerprint();
        if let Some(group) = self.pins.get_mut(key.as_str()) {
            group.count -= 1;
            if group.latest.id == old.id {
                let key = self.pin_ids.remove(&old.id).unwrap();
                if self.info.evicted_through.is_some_and(|id| old.id <= id) {
                    self.pin_bytes -= group.latest.bytes;
                }
                if let Some(last) = previous.filter(|_| group.count > 0) {
                    if self.info.evicted_through.is_some_and(|id| last.id <= id) {
                        self.pin_bytes += last.bytes;
                    }
                    self.pin_ids.insert(last.id, key);
                    group.latest = last;
                } else {
                    self.pins.remove(&key);
                }
            }
        }
    }
    pub(super) fn observe(
        &mut self,
        time: u64,
        mut record: Event,
        last: &mut u64,
    ) -> Result<(), String> {
        if *last >= LIVE_SAFE_INTEGER {
            return Err("Event IDs exhausted. Restart rogrid dev.".into());
        }
        let mut frames = vec![];
        let mut decl = None;
        let (category, class) = match &mut record {
            Event::Remote(r) => {
                if let Some(e) = self.schema().and_then(|s| {
                    s.endpoints
                        .iter()
                        .find(|e| wire_id(&e.specifier, &e.name) == r.wire)
                }) {
                    decl = Some(Location {
                        file: e.source_file.clone(),
                        line: e.line as usize,
                    });
                    for (arg, param) in r.args.iter_mut().zip(&e.params) {
                        if arg.name != param.name {
                            wire::redact(&mut arg.value, &param.name);
                            arg.name = param.name.clone();
                        }
                    }
                    if let Some(reason) = &r.reason
                        && let Some((i, actual)) = reason
                            .strip_prefix("argument ")
                            .and_then(|s| s.split_once(" got "))
                        && let Some(param) = i
                            .parse::<usize>()
                            .ok()
                            .and_then(|i| i.checked_sub(1))
                            .and_then(|i| e.params.get(i))
                    {
                        r.reason = Some(format!(
                            "{} expected {}, got {actual}",
                            param.name, param.ty
                        ));
                    }
                }
                frames.extend(
                    r.reason
                        .as_deref()
                        .and_then(parse_frame)
                        .iter()
                        .chain(&r.stack)
                        .filter_map(|f| self.map(f)),
                );
                r.stack = Vec::new();
                (
                    "remotes",
                    match r.outcome.as_str() {
                        "ok" => "",
                        "blocked" => "BLOCKED",
                        "rejected" => "REJECTED",
                        _ => "ERROR",
                    },
                )
            }
            Event::Log(l) => {
                if l.level == "info"
                    && (matches!(l.message.trim(), "Stack Begin" | "Stack End")
                        || l.message.starts_with("Script '") && parse_frame(&l.message).is_some())
                {
                    return Ok(());
                }
                if let (Some(source), Some(line)) = (l.source.take(), l.line.take()) {
                    l.stack.insert(0, Frame { source, line });
                }
                frames.extend(
                    l.message
                        .lines()
                        .filter_map(parse_frame)
                        .chain(std::mem::take(&mut l.stack))
                        .filter_map(|f| self.map(&f)),
                );
                (
                    "logs",
                    match l.level.as_str() {
                        "warning" => "WARNING",
                        "error" => "ERROR",
                        _ => "",
                    },
                )
            }
            Event::State(c) => {
                decl = self.declaration(&c.wire);
                ("state", "")
            }
        };
        frames.dedup();
        let mut event = Occurrence {
            id: *last + 1,
            at_ms: time,
            category: category.into(),
            class: class.into(),
            location: frames.first().cloned(),
            declaration: decl,
            frames,
            caller: None,
            partial: match &record {
                Event::Remote(r) => {
                    r.args.iter().any(|a| shortened(&a.value))
                        || r.returns.iter().flatten().any(shortened)
                }
                Event::State(c) => {
                    c.op == "partial" || c.before.iter().chain(&c.after).any(shortened)
                }
                Event::Log(_) => false,
            },
            record,
            bytes: 0,
            #[cfg(test)]
            clone_guard: None,
        };
        let fingerprint = (!class.is_empty()).then(|| event.fingerprint());
        if let Some(key) = &fingerprint
            && self.correlate(&mut event, key)
        {
            return Ok(());
        }
        *last += 1;
        self.info.newest_id = Some(*last);
        let totals = &mut self.info.totals;
        match &event.record {
            Event::Remote(r) => totals.remotes = totals.remotes.saturating_add(r.count),
            Event::State(_) => totals.state += 1,
            Event::Log(_) => totals.logs += 1,
        }
        event.bytes = event.retained_bytes(fingerprint.as_deref());
        let event = Arc::new(event);
        if let Some(key) = fingerprint {
            totals.problem_occurrences += 1;
            let key: Arc<str> = key.into();
            let prior = self.pins.remove(&key);
            if let Some(g) = &prior {
                self.pin_ids.remove(&g.latest.id);
                if self
                    .info
                    .evicted_through
                    .is_some_and(|id| g.latest.id <= id)
                {
                    self.pin_bytes -= g.latest.bytes;
                }
            }
            self.pin_ids.insert(event.id, key.clone());
            self.pins.insert(
                key,
                Group {
                    latest: event.clone(),
                    count: prior.as_ref().map_or(1, |g| g.count + 1),
                    first: prior.map_or(time, |g| g.first),
                },
            );
        }
        self.event_bytes += event.bytes;
        self.events.insert(event.id, event);
        self.trim_history();
        Ok(())
    }
    pub(super) fn trim_history(&mut self) {
        // Ring entries and pins share Arcs. Charge a pin separately only
        // after its representative leaves the ring. Undo records are short lived.
        let mut state = self.roster_bytes
            + self.state.bytes
            + self
                .staging
                .as_ref()
                .map_or(0, |(_, i)| i.bytes - i.shared_bytes);
        if let Some(saved) = &self.before_leave {
            let extra = saved.roster_bytes
                + if Arc::ptr_eq(&saved.state, &self.state) {
                    0
                } else {
                    saved.state.bytes
                };
            if state + extra + self.event_bytes + self.pin_bytes > LIVE_RUN_MEMORY_BYTES {
                self.before_leave = None;
            } else {
                state += extra;
            }
        }
        let budget = LIVE_RUN_MEMORY_BYTES.saturating_sub(state);
        while self.events.len() > LIVE_EVENTS_PER_RUN
            || self.event_bytes + self.pin_bytes + self.mirrors.bytes > budget
        {
            let Some((_, evicted)) = self.events.pop_first() else {
                break;
            };
            self.event_bytes -= evicted.bytes;
            if self.pin_ids.contains_key(&evicted.id) {
                self.pin_bytes += evicted.bytes;
            }
            self.info.evicted_through = Some(evicted.id);
            self.info.totals.evicted_events += 1;
        }
        // Preserve problem representatives ahead of temporary undo data.
        self.mirrors.trim(budget.saturating_sub(self.pin_bytes));
        while self.pin_bytes > budget {
            let Some((_, key)) = self.pin_ids.pop_first() else {
                break;
            };
            self.pin_bytes -= self.pins.remove(&key).unwrap().latest.bytes;
            self.info.totals.evicted_groups += 1;
        }
    }
    pub(crate) fn activity(
        &self,
        q: &ActivityQuery,
        base: u64,
        last: u64,
        budget: usize,
    ) -> Result<ActivityPage, String> {
        let show = q.show.as_deref().unwrap_or(MCP_DEFAULT_SHOW);
        let mut page = ActivityPage {
            show: show.into(),
            ..Default::default()
        };
        if let Some(id) = q.event_id {
            let item = self.find(id).ok_or("Event expired.")?;
            page.show = item.category.clone();
            if cost(item.as_ref()) + cost(&page) > budget {
                return Err("This event exceeds the Companion HTTP page size.".into());
            }
            page.detail = Some(item.clone());
            page.matched = 1;
            return Ok(page);
        }
        let after = q.after_id.unwrap_or(0);
        if after != 0 && (after <= base || after > last) {
            let reason = self
                .info
                .newest_id
                .map_or("No events have been recorded.".into(), |id| {
                    format!("The newest event here is #{id}.")
                });
            return Err(format!(
                "Unknown after_id {after}. {reason} Omit after_id to read recent activity."
            ));
        }
        page.gap = self.info.evicted_through.is_some_and(|id| id > after);
        page.new_run = after != 0 && after <= self.boundary;
        let search = q.search.as_ref().map(|s| s.to_lowercase());
        let limit = q.limit.unwrap_or(LIVE_DEFAULT_LIMIT);
        let mut all = BTreeMap::new();
        for e in self
            .events
            .values()
            .chain(self.pins.values().map(|g| &g.latest))
        {
            if e.id > after
                && (show == "all"
                    || show == e.category
                    || (show == "problems" && !e.class.is_empty()))
                && search.as_ref().is_none_or(|s| e.matches(s))
            {
                all.insert(e.id, e);
            }
        }
        let names = ShortNameTable::new(all.values().filter_map(|e| e.wire()));
        let mut rows: BTreeMap<std::borrow::Cow<str>, SelectedRow> = BTreeMap::new();
        if show == "problems" && search.is_none() && q.after_id.is_none() {
            for (key, g) in &self.pins {
                rows.insert(
                    key.as_ref().into(),
                    SelectedRow {
                        kind: "problem",
                        latest: &g.latest,
                        count: g.count,
                        first_at_ms: g.first,
                        window_ms: None,
                    },
                );
            }
            page.gap = self.info.totals.evicted_groups > 0;
        } else {
            let end = self.info.at_ms;
            let start = if q.after_id.is_some() {
                all.values().next().map_or(0, |e| e.at_ms)
            } else {
                0
            };
            let window = LIVE_BUSY_WINDOW_MS.min(end.saturating_sub(start));
            let busy = |e: &Occurrence| {
                if end.saturating_sub(e.at_ms) < window
                    || e.at_ms == start && end.saturating_sub(start) <= LIVE_BUSY_WINDOW_MS
                {
                    e.busy()
                } else {
                    None
                }
            };
            // A key can cost several rows until the sample crossing the
            // threshold collapses them to one. Find the longest fitting
            // prefix first, then fold only the weights in that prefix.
            if q.after_id.is_some() {
                let mut units = 0;
                let mut groups = BTreeMap::<String, (u64, usize)>::new();
                let mut named = BTreeSet::new();
                // Folded contributors go into candidates without the row wrapper.
                let envelope = cost(&json!({"kind":"occurrence","latest":null,"count":u64::MAX,
                    "firstAtMs":LIVE_SAFE_INTEGER,"windowMs":LIVE_BUSY_WINDOW_MS}));
                let mut bytes = cost(&page)
                    + cost(&LIVE_SAFE_INTEGER)
                    + cost(&all.len())
                    + r#","candidates":[]"#.len();
                let mut through = 0;
                for (&id, &e) in &all {
                    bytes += cost(e) + 1;
                    if let Some(w) = e.wire()
                        && named.insert(w)
                    {
                        bytes += cost(&w) + cost(&names.get(w)) + 2;
                    }
                    if bytes > budget {
                        break;
                    }
                    let group = if show == "problems" {
                        Some((e.fingerprint(), 1, 1))
                    } else {
                        busy(e).map(|(key, n)| (key, n, LIVE_BUSY_MIN_COUNT))
                    };
                    if let Some((key, weight, threshold)) = group {
                        let (total, size) = groups.entry(key).or_default();
                        units -= *size;
                        *total = total.saturating_add(weight);
                        *size = if *total >= threshold { 1 } else { *size + 1 };
                        units += *size;
                    } else {
                        units += 1;
                    }
                    if units <= limit && bytes + units * envelope <= budget {
                        through = id;
                    }
                }
                if through == 0 && !all.is_empty() {
                    return Err(
                        "This event exceeds the Companion HTTP page size. Narrow by match or show."
                            .into(),
                    );
                }
                page.more = all.last_key_value().is_some_and(|(&id, _)| id > through);
                page.matched_is_lower_bound = page.more;
                all.retain(|&id, _| id <= through);
            }
            let mut weights = BTreeMap::<String, u64>::new();
            for e in all.values() {
                if let Some((key, n)) = busy(e) {
                    let total = weights.entry(key).or_default();
                    *total = total.saturating_add(n);
                }
            }
            for e in all.values() {
                let (key, kind, n) = if show == "problems" {
                    (e.fingerprint(), "problem", 1)
                } else if let Some((key, n)) = busy(e)
                    && weights[&key] >= LIVE_BUSY_MIN_COUNT
                {
                    (key, "busy", n)
                } else {
                    let count = if let Event::Remote(r) = &e.record {
                        r.count
                    } else {
                        1
                    };
                    (e.id.to_string(), "occurrence", count)
                };
                let row = rows.entry(key.into()).or_insert(SelectedRow {
                    kind,
                    latest: e,
                    count: 0,
                    first_at_ms: e.at_ms,
                    window_ms: (kind == "busy").then_some(window),
                });
                row.latest = e;
                row.count = row.count.saturating_add(n);
                page.through_id = Some(e.id);
            }
        }
        page.matched = rows.len();
        page.more |= page.matched > limit;
        let mut rows: Vec<_> = rows.into_values().collect();
        rows.sort_by_key(|r| std::cmp::Reverse(r.latest.id));
        rows.truncate(limit);
        if q.after_id.is_none() {
            let mut bytes = cost(&page) + cost(&LIVE_SAFE_INTEGER);
            let mut named = BTreeSet::new();
            let take = rows
                .iter()
                .take_while(|row| {
                    bytes += cost(row) + 1;
                    if let Some(w) = row.latest.wire()
                        && named.insert(w)
                    {
                        bytes += cost(&w) + cost(&names.get(w)) + 2;
                    }
                    bytes <= budget
                })
                .count();
            if take == 0 && !rows.is_empty() {
                return Err(
                    "This event exceeds the Companion HTTP page size. Narrow by match or show."
                        .into(),
                );
            }
            if take < rows.len() {
                page.more = true;
                rows.truncate(take);
                page.through_id = rows.first().map(|r| r.latest.id);
            }
        }
        if show != "problems" {
            rows.reverse();
        }
        for row in &rows {
            if let Some(w) = row.latest.wire() {
                page.names.insert(w.into(), names.get(w).into());
            }
        }
        // Keep the remaining contributors flat. Together with rows[].latest
        // these form one complete, nonduplicated cursor prefix.
        if q.after_id.is_some()
            && let Some(boundary) = page.through_id
        {
            let shown = rows.iter().map(|r| r.latest.id).collect::<BTreeSet<_>>();
            page.candidates = all
                .range(..=boundary)
                .filter(|(id, _)| !shown.contains(id))
                .map(|(_, e)| (*e).clone())
                .collect();
        }
        page.rows = rows.into_iter().map(SelectedRow::into_owned).collect();
        Ok(page)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn parses_studio_locations() {
        for s in [
            "game.Shop:12: bad",
            "game.Shop:12 function buy",
            "game.Shop, line 12 - function buy",
            "Script 'game.Shop', Line 12 - function buy",
        ] {
            let frame = super::parse_frame(s).unwrap();
            assert_eq!(frame.line, 12);
            assert_eq!(frame.source, "game.Shop");
        }
    }
}
