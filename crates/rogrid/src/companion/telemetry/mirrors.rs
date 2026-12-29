//! Pair each remote with at most one server log and one client log, in
//! either arrival order. Timestamps can arrive out of order within a batch.
use super::*;

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Source {
    ServerWarning,
    ServerError,
    Client(Player),
}
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Signature {
    source: Source,
    message: String,
}

fn first_line(message: &str) -> &str {
    bare(message.lines().next().unwrap_or(""))
}
impl Signature {
    fn log(log: &Log) -> Option<Self> {
        let message = bare(&log.message);
        let (source, message) = match (log.side.as_str(), log.level.as_str()) {
            ("server", "warning") => (Source::ServerWarning, message),
            ("server", "error") => (Source::ServerError, first_line(message)),
            ("client", "error") => (Source::Client(log.player.clone()?), bare(message)),
            _ => return None,
        };
        Some(Self {
            source,
            message: message.into(),
        })
    }
    fn server(r: &Remote) -> Option<Self> {
        let reason = r.reason.as_deref().unwrap_or("");
        let message = match r.outcome.as_str() {
            "handler_error" if r.call == "event" => {
                return (!reason.is_empty()).then(|| Self {
                    source: Source::ServerError,
                    message: first_line(reason).into(),
                });
            }
            "handler_error" => format!("RoGrid: remote `{}` threw an error: {reason}", r.wire),
            "check_error" => format!("RoGrid: remote check threw an error: {reason}"),
            "send_error" => format!(
                "RoGrid: reliable outbox reached capacity; dropping event `{}`",
                r.wire
            ),
            _ => return None,
        };
        Some(Self {
            source: Source::ServerWarning,
            message,
        })
    }
    fn client(r: &Remote) -> Option<Self> {
        let (player, message) = if r.outcome == "send_error" {
            let target = r.target.as_ref()?;
            if target.mode != "fire" || target.count != 1 {
                return None;
            }
            (
                target.players.first()?,
                format!("RoGrid: failed to send response for {}", r.wire),
            )
        } else {
            if r.call != "request" {
                return None;
            }
            let message = match r.outcome.as_str() {
                "handler_error" => bare(r.reason.as_deref().filter(|s| !s.is_empty())?).into(),
                "check_error" | "blocked" => format!("RoGrid: check failed for {}", r.wire),
                "rejected" => format!("RoGrid: invalid arguments for {}", r.wire),
                _ => return None,
            };
            (r.actor.as_ref()?, message)
        };
        Some(Self {
            source: Source::Client(player.clone()),
            message,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Slot {
    at: u64,
    id: u64,
    client: bool,
}
type Lookup = (bool, Arc<Signature>, Slot);
struct Pending {
    log: bool,
    key: Arc<Signature>,
    previous: Option<Arc<Occurrence>>,
}
impl Pending {
    fn bytes(&self) -> usize {
        memory::map_entry::<Slot, Self>()
            + memory::map_entry::<Lookup, ()>()
            + memory::arc_bytes::<Signature>()
            + self.key.message.heap()
            + match &self.key.source {
                Source::Client(player) => player.heap(),
                _ => 0,
            }
            + self
                .previous
                .as_ref()
                .map_or(0, |e| e.bytes + memory::map_entry::<u64, Slot>())
    }
}

#[derive(Default)]
pub(super) struct Mirrors {
    by_time: BTreeMap<Slot, Pending>,
    by_message: BTreeSet<Lookup>,
    // A later pending log may have to restore its predecessor as the pin.
    successor: BTreeMap<u64, Slot>,
    pub(super) bytes: usize,
}
impl Mirrors {
    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.by_time.len()
    }

    fn insert(&mut self, slot: Slot, pending: Pending) {
        self.bytes += pending.bytes();
        if let Some(old) = &pending.previous {
            self.successor.insert(old.id, slot);
        }
        self.by_message
            .insert((pending.log, pending.key.clone(), slot));
        self.by_time.insert(slot, pending);
    }
    fn remove(&mut self, slot: Slot) -> Pending {
        let pending = self.by_time.remove(&slot).unwrap();
        self.bytes -= pending.bytes();
        if let Some(old) = &pending.previous {
            self.successor.remove(&old.id);
        }
        self.by_message
            .remove(&(pending.log, pending.key.clone(), slot));
        pending
    }
    fn take_match(&mut self, log: bool, key: &Arc<Signature>, at: u64) -> Option<(u64, Pending)> {
        let start = Slot {
            at: at.saturating_sub(LIVE_DEDUP_MS),
            id: 0,
            client: false,
        };
        let end = Slot {
            at: at + LIVE_DEDUP_MS,
            id: u64::MAX,
            client: true,
        };
        let &(_, _, slot) = self
            .by_message
            .range((log, key.clone(), start)..=(log, key.clone(), end))
            .next()?;
        Some((slot.id, self.remove(slot)))
    }
    fn splice(&mut self, id: u64, previous: &Option<Arc<Occurrence>>) {
        if let Some(slot) = self.successor.remove(&id) {
            let next = self.by_time.get_mut(&slot).unwrap();
            self.bytes -= next.bytes();
            next.previous.clone_from(previous);
            if let Some(old) = previous {
                self.successor.insert(old.id, slot);
            }
            self.bytes += next.bytes();
        }
    }
    pub(super) fn expire(&mut self, now: u64) {
        while let Some(&slot) = self.by_time.keys().next()
            && now.saturating_sub(slot.at) > LIVE_DEDUP_MS
        {
            self.remove(slot);
        }
    }
    pub(super) fn trim(&mut self, budget: usize) {
        while self.bytes > budget {
            let slot = *self.by_time.keys().next().unwrap();
            self.remove(slot);
        }
    }
}

impl Run {
    pub(super) fn correlate(&mut self, event: &mut Occurrence, fingerprint: &str) -> bool {
        let log = matches!(event.record, Event::Log(_));
        let keys = match &event.record {
            Event::Log(l) => [Signature::log(l), None],
            Event::Remote(r) => [Signature::server(r), Signature::client(r)],
            Event::State(_) => return false,
        };
        for key in keys.into_iter().flatten() {
            let client = matches!(key.source, Source::Client(_));
            let key = Arc::new(key);
            let mut matched = false;
            while let Some((id, pending)) = self.mirrors.take_match(!log, &key, event.at_ms) {
                let Some(old) = self.find(id).cloned() else {
                    continue;
                };
                if log {
                    if client && let Some(caller) = event.location.clone() {
                        self.replace(&old, caller);
                    }
                    return true;
                }
                if client {
                    event.caller = old.location.clone();
                }
                self.mirrors.splice(id, &pending.previous);
                self.unmirror(&old, pending.previous);
                matched = true;
                break;
            }
            if !matched {
                let previous = if log {
                    self.pins.get(fingerprint).map(|g| g.latest.clone())
                } else {
                    None
                };
                self.mirrors.insert(
                    Slot {
                        at: event.at_ms,
                        id: event.id,
                        client,
                    },
                    Pending { log, key, previous },
                );
            }
        }
        false
    }
}
