use super::*;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Change {
    pub wire: String,
    pub key: Key,
    pub path: String,
    pub op: String,
    pub before: Option<Value>,
    pub after: Option<Value>,
    pub viewers_before: Vec<Player>,
    pub viewers_after: Vec<Player>,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatePage {
    pub path: Option<String>,
    pub items: Vec<StateItem>,
    pub matched: usize,
    pub more: bool,
    pub partial: bool,
    pub before_leave_at_ms: Option<u64>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StateItem {
    pub path: String,
    pub wire: String,
    pub store_kind: String,
    pub public: bool,
    pub ready: bool,
    pub row_count: u64,
    pub key: Option<Key>,
    pub value: Option<Value>,
    pub viewers: Vec<Player>,
    pub viewers_partial: bool,
    pub viewers_scope: String,
    pub declaration: Option<Location>,
    pub recent: Option<Occurrence>,
    pub partial: bool,
}
#[derive(Clone, Default)]
pub(super) struct Image {
    stores: BTreeMap<String, Store>,
    rows: BTreeMap<(String, String), Arc<Row>>,
    pub(super) bytes: usize,
    // During checkpoint assembly, unchanged rows share their allocation
    // with the committed image and only count once against run retention.
    pub(super) shared_bytes: usize,
    pub partial: bool,
}
impl Image {
    pub fn incomplete(&self) -> bool {
        self.partial || self.stores.values().any(|s| s.partial)
    }
    pub fn store(&mut self, s: Store, budget: usize) {
        let bytes = self.bytes - self.stores.get(&s.wire).map_or(0, Store::retained_bytes)
            + s.retained_bytes();
        if bytes > budget + self.shared_bytes {
            self.partial = true;
            return;
        }
        self.bytes = bytes;
        self.stores.insert(s.wire.clone(), s);
    }
}
fn row_key(k: &Key) -> String {
    match k {
        Key::Player { player } => format!("p{}", player.id),
        Key::Team { id, .. } => format!("t{id}"),
        Key::Number { value } => {
            let n = value.as_f64().expect("finite JSON number");
            format!("n{}", if n == 0.0 { 0.0 } else { n })
        }
        _ => k.suffix(),
    }
}
fn viewers(row: &Row, roster: &[Player]) -> Vec<Player> {
    if row.grants.is_none() && row.exclusions.is_none() {
        return Vec::new();
    }
    let set = row
        .grants
        .iter()
        .chain(&row.exclusions)
        .flatten()
        .map(|p| p.id)
        .collect::<std::collections::HashSet<_>>();
    roster
        .iter()
        .filter(|p| match (&row.key, &row.grants) {
            (Key::Player { player }, Some(_)) => p.id == player.id,
            (_, Some(_)) => set.contains(&p.id),
            _ => !set.contains(&p.id),
        })
        .cloned()
        .collect()
}
fn children(value: &Value) -> &[Value] {
    value["entries"].as_array().map_or(&[], Vec::as_slice)
}
fn child<'a>(value: &'a Value, key: &Value) -> Option<&'a Value> {
    children(value)
        .iter()
        .find(|e| compare_keys(&e["key"], key).is_eq())
        .map(|e| &e["value"])
}
// Both entry lists are already sorted by the wire validator. Walk them in
// lockstep and publish each leaf immediately, without cloning whole subtrees
// or accumulating a potentially huge list of changes.
fn diff(
    base: &Change,
    path: &mut String,
    before: Option<&Value>,
    after: Option<&Value>,
    emit: &mut impl FnMut(Change) -> Result<(), String>,
) -> Result<(), String> {
    if before == after {
        return Ok(());
    }
    if let (Some(a), Some(b)) = (before, after)
        && a["kind"] == "table"
        && b["kind"] == "table"
        && a["partial"] == false
        && b["partial"] == false
    {
        let (mut left, mut right) = (children(a).iter().peekable(), children(b).iter().peekable());
        while left.peek().is_some() || right.peek().is_some() {
            let order = match (left.peek(), right.peek()) {
                (Some(a), Some(b)) => compare_keys(&a["key"], &b["key"]),
                (Some(_), None) => std::cmp::Ordering::Less,
                _ => std::cmp::Ordering::Greater,
            };
            let old = if order.is_gt() { None } else { left.next() };
            let new = if order.is_lt() { None } else { right.next() };
            let len = path.len();
            path.push_str(&selector(&old.or(new).unwrap()["key"]));
            diff(
                base,
                path,
                old.map(|e| &e["value"]),
                new.map(|e| &e["value"]),
                emit,
            )?;
            path.truncate(len);
        }
        return Ok(());
    }
    emit(Change {
        path: path.clone(),
        before: before.cloned(),
        after: after.cloned(),
        op: if before.is_none() {
            "add"
        } else if after.is_none() {
            "remove"
        } else {
            "edit"
        }
        .into(),
        ..base.clone()
    })
}

impl Run {
    pub(super) fn image_budget(&self, snapshot: Option<u64>) -> usize {
        LIVE_RUN_MEMORY_BYTES.saturating_sub(
            self.roster_bytes
                + if snapshot.is_some() {
                    self.state.bytes
                } else {
                    0
                },
        )
    }
    pub(super) fn image(&mut self, snapshot: Option<u64>) -> Option<&mut Image> {
        if let Some(id) = snapshot {
            if let Some((current, image)) = &mut self.staging
                && *current == id
            {
                return Some(Arc::make_mut(image));
            }
            self.needs_snapshot = true;
            return None;
        }
        // The recorder queues ordinary state changes until snapshot_end.
        // Never allow a late checkpoint to overwrite a newer increment.
        if self.staging.take().is_some() {
            self.needs_snapshot = true;
        }
        Some(Arc::make_mut(&mut self.state))
    }
    pub(super) fn declaration(&self, wire: &str) -> Option<Location> {
        self.schema()?
            .states
            .iter()
            .find(|s| wire_id(&s.specifier, &s.name) == wire)
            .map(|s| Location {
                file: s.source_file.clone(),
                line: s.line as usize,
            })
    }
    pub(super) fn apply_row(
        &mut self,
        mut row: Row,
        time: u64,
        last: &mut u64,
    ) -> Result<(), String> {
        let snapshot = row.snapshot.take();
        let budget = self.image_budget(snapshot);
        let key = (row.wire.clone(), row_key(&row.key));
        let committed = snapshot.and_then(|_| self.state.rows.get(&key).cloned());
        let Some(image) = self.image(snapshot) else {
            return Ok(());
        };
        let Some(store) = image.stores.get(&row.wire) else {
            image.partial = true;
            self.needs_snapshot = true;
            return Ok(());
        };
        if row.op == "invalid" {
            if let Some(old) = image.rows.get(&key).or(committed.as_ref()) {
                row.grants.clone_from(&old.grants);
                row.exclusions.clone_from(&old.exclusions);
                row.viewers_partial = old.viewers_partial;
            } else if row.grants.is_none() && row.exclusions.is_none() {
                row.viewers_partial = true;
            }
        }
        if (row.grants.is_some() && store.public || row.exclusions.is_some() && !store.public)
            || !matches!(
                (&row.key, store.store_kind.as_str()),
                (Key::Global, "global")
                    | (Key::Player { .. }, "player")
                    | (
                        Key::String { .. } | Key::Number { .. } | Key::Team { .. },
                        "dict"
                    )
            )
        {
            image.partial = true;
            return Ok(());
        }
        let before = image.rows.remove(&key);
        let index_bytes =
            memory::map_entry::<(String, String), Arc<Row>>() + key.0.heap() + key.1.heap();
        if let Some(old) = &before {
            let bytes = old.retained_bytes();
            image.bytes -= index_bytes + bytes;
            if committed.as_ref().is_some_and(|r| Arc::ptr_eq(r, old)) {
                image.shared_bytes -= bytes;
            }
        }
        let shared = committed.filter(|old| **old == row);
        let reused = shared.is_some();
        let row = shared.unwrap_or_else(|| Arc::new(row));
        if row.op != "remove" {
            let bytes = row.retained_bytes();
            let extra = index_bytes + if reused { 0 } else { bytes };
            if image.bytes + extra > budget + image.shared_bytes {
                image.partial = true;
                self.needs_snapshot = true;
                return Ok(());
            }
            if reused {
                image.shared_bytes += bytes;
            }
            image.bytes += index_bytes + bytes;
            image.rows.insert(key, row.clone());
        }
        // An invalid observation is a gap, not evidence of deletion or of
        // a subsequent addition or access change.
        if snapshot.is_some()
            || !store.ready
            || row.op == "invalid"
            || before.as_ref().is_some_and(|old| old.op == "invalid")
        {
            return Ok(());
        }
        let mut change = Change {
            wire: row.wire.clone(),
            key: row.key.clone(),
            path: row.key.suffix(),
            op: String::new(),
            before: None,
            after: None,
            viewers_before: before
                .as_ref()
                .map_or_else(Vec::new, |r| viewers(r, &self.info.players)),
            viewers_after: if row.op == "put" {
                viewers(&row, &self.info.players)
            } else {
                vec![]
            },
        };
        diff(
            &change,
            &mut change.path.clone(),
            before.as_ref().and_then(|r| r.value.as_ref()),
            row.value.as_ref(),
            &mut |item| self.observe(time, Event::State(item), last),
        )?;
        if before.is_some() && row.op == "put" && change.viewers_after != change.viewers_before {
            change.op = "access".into();
            self.observe(time, Event::State(change), last)?;
        }
        Ok(())
    }
    pub(crate) fn state_page(&self, q: &StateQuery, budget: usize) -> Result<StatePage, String> {
        let mut page = StatePage {
            partial: self.needs_snapshot || self.staging.is_some(),
            ..Default::default()
        };
        let (image, players, players_partial) = if self.info.final_seen
            && let Some(saved) = &self.before_leave
        {
            page.before_leave_at_ms = Some(saved.at_ms);
            (&saved.state, &saved.players, saved.players_partial)
        } else {
            (&self.state, &self.info.players, self.info.players_partial)
        };
        page.partial |= image.partial;
        let mut stores = image.stores.clone();
        if let Some(schema) = self.schema() {
            for s in &schema.states {
                if self
                    .info
                    .place
                    .as_ref()
                    .is_some_and(|p| !s.places.is_empty() && !s.places.contains(p))
                {
                    continue;
                }
                let wire = wire_id(&s.specifier, &s.name);
                stores.entry(wire.clone()).or_insert_with(|| Store {
                    wire,
                    store_kind: s.kind.clone(),
                    public: s.visibility == "public",
                    ready: false,
                    row_count: 0,
                    partial: false,
                    snapshot: None,
                });
            }
        }
        let names = ShortNameTable::new(stores.keys().map(String::as_str));
        let mut sorted = stores.values().collect::<Vec<_>>();
        sorted.sort_by_key(|s| names.get(&s.wire));
        let mut keys = vec![];
        if let Some(path) = &q.path {
            let mut matches = vec![];
            for s in &sorted {
                let short = s
                    .wire
                    .rsplit('/')
                    .next()
                    .unwrap_or(&s.wire)
                    .replacen(':', ".", 1);
                for name in [&s.wire, &short] {
                    if let Some(tail) = path.strip_prefix(name)
                        && (tail.is_empty() || tail.starts_with(['[', '.']))
                    {
                        matches.push((name.len(), *s, tail));
                    }
                }
            }
            matches.sort_by_key(|m| std::cmp::Reverse(m.0));
            let Some(&(length, s, tail)) = matches.first() else {
                return Err("Unknown store. Copy a path from rogrid_state.".into());
            };
            let choices = matches
                .iter()
                .filter(|m| m.0 == length)
                .map(|m| m.1.wire.clone())
                .collect::<BTreeSet<_>>();
            if choices.len() > 1 {
                return Err(format!(
                    "Ambiguous path. Use {}.",
                    choices.into_iter().collect::<Vec<_>>().join(" or ")
                ));
            }
            sorted = vec![s];
            keys = selectors(tail)?;
            page.path = Some(path.clone());
        }
        let limit = q.limit.unwrap_or(LIVE_DEFAULT_LIMIT);
        page.matched = sorted.len();
        let mut room = budget.saturating_sub(cost(&page) + cost(&usize::MAX));
        for s in sorted.into_iter().take(limit) {
            let mut rows = image
                .rows
                .range((s.wire.clone(), String::new())..)
                .take_while(|((w, _), _)| w == &s.wire)
                .map(|(_, r)| r.as_ref())
                .collect::<Vec<_>>();
            rows.sort_by(|a, b| match (&a.key, &b.key) {
                (Key::Player { player: a }, Key::Player { player: b }) => a.cmp(b),
                (Key::Team { name: a, id: i }, Key::Team { name: b, id: j }) => (a, i).cmp(&(b, j)),
                (Key::Number { value: a }, Key::Number { value: b }) => {
                    compare_keys(&json!(a), &json!(b))
                }
                (Key::Number { .. }, _) | (_, Key::Team { .. }) => std::cmp::Ordering::Less,
                (_, Key::Number { .. }) | (Key::Team { .. }, _) => std::cmp::Ordering::Greater,
                _ => a.key.suffix().cmp(&b.key.suffix()),
            });
            let incomplete = s.partial || page.partial || rows.len() < (s.row_count as usize);
            let name = names.get(&s.wire);
            let mut item = StateItem {
                path: name.into(),
                wire: s.wire.clone(),
                store_kind: s.store_kind.clone(),
                public: s.public,
                ready: s.ready,
                row_count: s.row_count,
                key: None,
                value: None,
                viewers: vec![],
                viewers_partial: players_partial,
                viewers_scope: "store".into(),
                declaration: self.declaration(&s.wire),
                recent: None,
                partial: incomplete,
            };
            let keyed = s.store_kind != "global";
            if !s.ready {
                if !page.push(item, &mut room) {
                    break;
                }
                continue;
            }
            if q.path.is_some() && incomplete {
                page.partial = true;
            }
            if keyed && keys.is_empty() && (q.path.is_some() || rows.len() != 1) {
                item.viewers_scope = "anyRow".into();
                item.viewers_partial |= incomplete || rows.iter().any(|r| r.viewers_partial);
                item.viewers = rows
                    .iter()
                    .flat_map(|r| viewers(r, players))
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .collect();
                if !page.push(item.clone(), &mut room) {
                    break;
                }
                if q.path.is_some() {
                    page.matched = rows.len();
                    page.more = rows.len() > limit;
                    for row in rows.iter().take(limit) {
                        let mut entry = item.clone();
                        entry.path.push_str(&row.key.suffix());
                        entry.key = Some(row.key.clone());
                        entry.value = row.value.clone();
                        entry.viewers_scope = "row".into();
                        entry.viewers = viewers(row, players);
                        entry.viewers_partial = players_partial || row.viewers_partial;
                        entry.partial =
                            row.op == "invalid" || row.value.as_ref().is_some_and(shortened);
                        if !page.push(entry, &mut room) {
                            break;
                        }
                    }
                }
                continue;
            }
            let row = if keyed && !keys.is_empty() {
                rows.into_iter().find(|r| r.key.matches(&keys[0]))
            } else {
                rows.first().copied()
            };
            if let Some(row) = row {
                item.path.push_str(&row.key.suffix());
                item.key = Some(row.key.clone());
                item.viewers = viewers(row, players);
                item.viewers_partial |= row.viewers_partial;
                item.partial |= row.op == "invalid";
                if keyed {
                    item.viewers_scope = "row".into();
                }
                let mut value = row.value.as_ref();
                for key in keys.iter().skip(usize::from(keyed)) {
                    let Some(next) = value.and_then(|v| child(v, key)) else {
                        if item.partial
                            || value.is_some_and(|v| {
                                v["partial"] == true
                                    || matches!(v["kind"].as_str(), Some("cut" | "redacted"))
                            })
                        {
                            page.partial = true;
                            return Ok(page);
                        }
                        return Err("No row matches this path.".into());
                    };
                    value = Some(next);
                    item.path.push_str(&selector(key));
                }
                item.partial |= value.is_some_and(shortened);
                // Expanded tables are returned as children. Avoid repeating a
                // potentially multi-megabyte value in the parent and each child.
                let entries = value.map_or(&[][..], children);
                let child = item.clone();
                if q.path.is_none() || entries.is_empty() {
                    item.value = value.cloned();
                }
                let suffix = &item.path[name.len()..];
                item.recent = self
                    .events
                    .values()
                    .rev()
                    .find(|event| {
                        let Event::State(c) = &event.record else {
                            return false;
                        };
                        c.wire == s.wire
                            && c.path
                                .strip_prefix(suffix)
                                .is_some_and(|tail| tail.is_empty() || tail.starts_with(['.', '[']))
                    })
                    .map(|event| (**event).clone());
                if !page.push(item, &mut room) {
                    break;
                }
                if q.path.is_some() && value.is_some() {
                    page.matched = entries.len();
                    page.more |= entries.len() > limit;
                    for e in entries.iter().take(limit) {
                        let mut child = child.clone();
                        child.path.push_str(&selector(&e["key"]));
                        child.value = Some(e["value"].clone());
                        child.partial = shortened(&e["value"]);
                        if !page.push(child, &mut room) {
                            break;
                        }
                    }
                }
            } else if !keys.is_empty() {
                if !incomplete {
                    return Err("No row matches this path.".into());
                }
                page.partial = true;
            } else {
                if !page.push(item, &mut room) {
                    break;
                }
            }
        }
        if q.path.is_none() {
            page.more |= page.matched > limit;
        }

        Ok(page)
    }
}
impl StatePage {
    pub(super) fn push(&mut self, item: StateItem, room: &mut usize) -> bool {
        let mut item = item;
        let mut needed = cost(&item) + usize::from(!self.items.is_empty());
        if needed > *room && item.recent.is_some() {
            item.recent = None;
            self.more = true;
            needed = cost(&item) + usize::from(!self.items.is_empty());
        }
        if needed > *room {
            self.more = true;
            return false;
        }
        *room -= needed;
        self.items.push(item);
        true
    }
}
