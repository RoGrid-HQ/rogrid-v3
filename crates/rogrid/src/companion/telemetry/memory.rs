//! Retention counts owned allocations. JSON length is used separately for HTTP pages.
use super::*;

const WORD: usize = size_of::<usize>();

// Allow for allocator bookkeeping and alignment, including tiny key strings.
fn allocation(bytes: usize) -> usize {
    if bytes == 0 {
        0
    } else {
        (bytes + WORD).next_multiple_of(2 * WORD).max(4 * WORD)
    }
}

pub(super) fn arc_bytes<T>() -> usize {
    allocation(size_of::<T>() + 2 * WORD)
}

// Amortize half-full B-tree nodes, including their links and headers.
pub(super) fn map_entry<K, V>() -> usize {
    2 * (size_of::<(K, V)>() + 2 * WORD)
}

// Only allocations reached through a value. Its inline storage is already
// included in the containing struct, vector capacity, or map node.
pub(super) trait Heap {
    fn heap(&self) -> usize;
}
impl Heap for String {
    fn heap(&self) -> usize {
        allocation(self.capacity())
    }
}
impl<T: Heap> Heap for Option<T> {
    fn heap(&self) -> usize {
        self.as_ref().map_or(0, Heap::heap)
    }
}
impl<T: Heap> Heap for Vec<T> {
    fn heap(&self) -> usize {
        allocation(self.capacity() * size_of::<T>()) + self.iter().map(Heap::heap).sum::<usize>()
    }
}
impl Heap for Value {
    fn heap(&self) -> usize {
        match self {
            Value::String(s) => s.heap(),
            Value::Array(values) => values.heap(),
            Value::Object(fields) => {
                // serde_json uses std's BTreeMap. Every validated projection
                // object fits in one leaf, even a two-field numeric entry
                // allocates the full leaf (11 key and value slots).
                const LEAF_SLOTS: usize = 11;
                let leaf = allocation(2 * WORD + LEAF_SLOTS * size_of::<(String, Value)>());
                let nodes = if fields.len() <= LEAF_SLOTS {
                    leaf
                } else {
                    fields.len() * map_entry::<String, Value>()
                };
                nodes
                    + fields
                        .iter()
                        .map(|(key, value)| key.heap() + value.heap())
                        .sum::<usize>()
            }
            _ => 0,
        }
    }
}
impl Heap for Player {
    fn heap(&self) -> usize {
        self.name.heap()
    }
}
impl Heap for Key {
    fn heap(&self) -> usize {
        match self {
            Key::Player { player } => player.heap(),
            Key::String { value } => value.heap(),
            Key::Team { name, .. } => name.heap(),
            _ => 0,
        }
    }
}
impl Heap for Location {
    fn heap(&self) -> usize {
        self.file.heap()
    }
}
impl Heap for Frame {
    fn heap(&self) -> usize {
        self.source.heap()
    }
}
impl Heap for Arg {
    fn heap(&self) -> usize {
        self.name.heap() + self.value.heap()
    }
}
impl Heap for Target {
    fn heap(&self) -> usize {
        self.mode.heap() + self.players.heap()
    }
}
impl Heap for Event {
    fn heap(&self) -> usize {
        match self {
            Event::Remote(r) => {
                allocation(size_of::<Remote>())
                    + r.wire.heap()
                    + r.direction.heap()
                    + r.call.heap()
                    + r.actor.heap()
                    + r.target.heap()
                    + r.args.heap()
                    + r.returns.heap()
                    + r.validation.heap()
                    + r.checks.heap()
                    + r.outcome.heap()
                    + r.reason.heap()
                    + r.stack.heap()
            }
            Event::Log(l) => {
                l.side.heap()
                    + l.player.heap()
                    + l.level.heap()
                    + l.message.heap()
                    + l.stack.heap()
                    + l.source.heap()
            }
            Event::State(c) => {
                c.wire.heap()
                    + c.key.heap()
                    + c.path.heap()
                    + c.op.heap()
                    + c.before.heap()
                    + c.after.heap()
                    + c.viewers_before.heap()
                    + c.viewers_after.heap()
            }
        }
    }
}
impl Occurrence {
    pub(super) fn retained_bytes(&self, fingerprint: Option<&str>) -> usize {
        // Charge both pin indexes to the representative. Superseded events
        // keep this conservative reservation until they leave history.
        let pin = fingerprint.map_or(0, |key| {
            allocation(2 * WORD + key.len())
                + map_entry::<Arc<str>, Group>()
                + map_entry::<u64, Arc<str>>()
        });
        pin + arc_bytes::<Self>()
            + map_entry::<u64, Arc<Self>>()
            + self.category.heap()
            + self.class.heap()
            + self.record.heap()
            + self.location.heap()
            + self.declaration.heap()
            + self.frames.heap()
            + self.caller.heap()
    }
}
impl Row {
    pub(super) fn retained_bytes(&self) -> usize {
        arc_bytes::<Self>()
            + self.wire.heap()
            + self.key.heap()
            + self.op.heap()
            + self.value.heap()
            + self.grants.heap()
            + self.exclusions.heap()
    }
}
impl Store {
    pub(super) fn retained_bytes(&self) -> usize {
        map_entry::<String, Self>()
            + allocation(self.wire.len())
            + self.wire.heap()
            + self.store_kind.heap()
    }
}
