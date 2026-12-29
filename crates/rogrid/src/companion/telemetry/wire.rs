use super::*;

// serde_json's default depth counts every wire wrapper. Check nesting iteratively
// before allowing the decoder to process a full Luau projection.
pub(crate) fn decode_live<T: serde::de::DeserializeOwned>(input: &[u8]) -> serde_json::Result<T> {
    let (mut depth, mut quoted, mut escaped) = (0usize, false, false);
    for &byte in input {
        if escaped {
            escaped = false;
        } else if quoted && byte == b'\\' {
            escaped = true;
        } else if byte == b'"' {
            quoted = !quoted;
        } else if !quoted {
            match byte {
                b'[' | b'{' => {
                    depth += 1;
                    if depth > LIVE_JSON_DEPTH {
                        return Err(serde::de::Error::custom(
                            "Live JSON nesting exceeds the projection depth",
                        ));
                    }
                }
                b']' | b'}' => depth = depth.saturating_sub(1),
                _ => {}
            }
        }
    }
    let mut decoder = serde_json::Deserializer::from_slice(input);
    decoder.disable_recursion_limit();
    let result = T::deserialize(&mut decoder)?;
    decoder.end()?;
    Ok(result)
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(deny_unknown_fields)]
pub struct Player {
    pub name: String,
    pub id: i64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Drops {
    pub normal: u64,
    pub problems: u64,
    pub logs: u64,
    pub state: u64,
}
impl Drops {
    pub fn any(&self) -> bool {
        self.normal > 0 || self.problems > 0 || self.logs > 0 || self.state > 0
    }
    pub(super) fn merge(&mut self, other: Self) {
        self.normal = self.normal.max(other.normal);
        self.problems = self.problems.max(other.problems);
        self.logs = self.logs.max(other.logs);
        self.state = self.state.max(other.state);
    }
}
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Open {
    pub run_id: String,
    pub build: String,
    pub build_mixed: bool,
}
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Batch {
    pub run_id: String,
    pub build: String,
    pub seq: u64,
    pub at_ms: u64,
    pub players: Vec<Player>,
    pub players_partial: bool,
    pub dropped: Drops,
    pub records: Vec<Record>,
    #[serde(rename = "final")]
    pub terminal: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Key {
    Global,
    Player { player: Player },
    String { value: String },
    Number { value: serde_json::Number },
    Team { id: u64, name: String },
}
impl Key {
    pub fn suffix(&self) -> String {
        match self {
            Self::Global => String::new(),
            Self::Player { player } => selector(&json!(player.name)),
            Self::String { value } => selector(&json!(value)),
            Self::Number { value } => format!("[{value}]"),
            Self::Team { id, .. } => format!("[team={id}]"),
        }
    }
    pub(super) fn matches(&self, v: &Value) -> bool {
        match self {
            Self::Global => false,
            Self::Player { player } => v == &player.name || v.as_i64() == Some(player.id),
            Self::String { value } => v == value,
            Self::Number { value } => v.as_f64() == value.as_f64(),
            Self::Team { id, .. } => v["team"].as_u64() == Some(*id),
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Arg {
    pub name: String,
    pub value: Value,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Target {
    pub mode: String,
    pub count: u64,
    pub players: Vec<Player>,
    pub partial: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Frame {
    pub source: String,
    pub line: usize,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Remote {
    pub wire: String,
    pub direction: String,
    pub call: String,
    pub unreliable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actor: Option<Player>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<Target>,
    pub args: Vec<Arg>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub returns: Option<Vec<Value>>,
    pub validation: String,
    pub checks: String,
    pub outcome: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub check_index: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub handler_us: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub queued: Option<bool>,
    pub count: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stack: Vec<Frame>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Log {
    pub side: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub player: Option<Player>,
    pub level: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stack: Vec<Frame>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Store {
    pub wire: String,
    pub store_kind: String,
    pub public: bool,
    pub ready: bool,
    pub row_count: u64,
    pub partial: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snapshot: Option<u64>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Row {
    pub wire: String,
    pub key: Key,
    pub op: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grants: Option<Vec<Player>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exclusions: Option<Vec<Player>>,
    pub viewers_partial: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snapshot: Option<u64>,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Data {
    Remote(Box<Remote>),
    Log(Log),
    SnapshotBegin { snapshot: u64 },
    SnapshotEnd { snapshot: u64, partial: bool },
    Store(Store),
    Row(Row),
}
#[derive(Debug, Serialize, Deserialize)]
pub struct Record {
    #[serde(rename = "atMs")]
    pub at_ms: u64,
    #[serde(flatten)]
    pub data: Data,
}

pub fn valid_build(s: &str) -> bool {
    s.len() == LIVE_BUILD_BYTES * 2
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}
pub fn valid_guid(s: &str) -> bool {
    s.len() == LIVE_GUID_CHARS
        && s.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
}
fn valid_name(s: &str) -> bool {
    !s.is_empty() && !s.chars().any(char::is_control)
}
fn player(p: &Player) -> bool {
    p.id.unsigned_abs() <= LIVE_SAFE_INTEGER && valid_name(&p.name)
}
fn players(list: &[Player]) -> bool {
    let mut seen = BTreeSet::new();
    list.iter().all(|p| player(p) && seen.insert(p.id))
}
fn stack(frames: &[Frame]) -> bool {
    frames
        .iter()
        .all(|f| valid_name(&f.source) && f.line > 0 && f.line as u64 <= LIVE_SAFE_INTEGER)
}
fn sensitive_suffix(key: &str) -> Option<&'static str> {
    let key = key
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect::<String>()
        .to_ascii_lowercase();
    LIVE_REDACT_KEYS
        .iter()
        .copied()
        .find(|suffix| key.ends_with(suffix))
}
fn sensitive(key: &str) -> bool {
    sensitive_suffix(key).is_some()
}
// A JSON string embedded in another log string may still have its outer
// quotes escaped. Match the same quoting level, skipping embedded quotes.
fn quoted_end(value: &str) -> Option<usize> {
    let inner = value.trim_start_matches('\\');
    let quote @ ('"' | '\'') = inner.chars().next()? else {
        return None;
    };
    let prefix = value.len() - inner.len();
    let mut slashes = 0;
    for (i, c) in inner.char_indices().skip(1) {
        if c == '\\' {
            slashes += 1;
            continue;
        }
        if c == quote && slashes % (2 * (prefix + 1)) == prefix {
            return Some(prefix + i + 1);
        }
        slashes = 0;
    }
    Some(value.len())
}
pub fn sanitize_text(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find(|c: char| c.is_ascii_alphanumeric()) {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let end = rest
            .find(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '_' | '-'))
            .unwrap_or(rest.len());
        let key = &rest[..end];
        out.push_str(key);
        rest = &rest[end..];
        let tail = rest.trim_start_matches([' ', '\t', '"', '\'', '\\', ']']);
        let suffix = sensitive_suffix(key);
        let bearer = key.eq_ignore_ascii_case("bearer");
        if (suffix.is_some() && tail.starts_with([':', '='])) || (bearer && rest.starts_with(' ')) {
            let value = if bearer {
                tail
            } else {
                tail[1..].trim_start_matches([' ', '\t'])
            };
            let end = if let Some(end) = quoted_end(value) {
                end
            } else if matches!(suffix, Some("authorization" | "cookie")) {
                // Auth schemes can have multiple words, cookies multiple pairs.
                value.find(['\r', '\n']).unwrap_or(value.len())
            } else {
                value
                    .find([' ', '\n', '\r', '\t', ',', ';', '}'])
                    .unwrap_or(value.len())
            };
            out.push_str(if bearer { " <redacted>" } else { "=<redacted>" });
            rest = &value[end..];
        }
    }
    out.push_str(rest);
    out
}
pub(super) fn redact(v: &mut Value, key: &str) -> bool {
    if sensitive(key) && (v.is_string() || v["kind"] == "table") {
        *v = json!({"kind":"redacted"});
        return true;
    }
    false
}
fn validate_value(v: &mut Value, key: &str, depth: usize) -> bool {
    if depth > LIVE_MAX_RECURSION_DEPTH {
        return false;
    }
    if let Some(s) = v.as_str() {
        *v = if sensitive(key) {
            json!({"kind":"redacted"})
        } else {
            json!(sanitize_text(s))
        };
        return true;
    }
    if v.is_boolean() || v.is_number() {
        return true;
    }
    let Some(obj) = v.as_object_mut() else {
        return false;
    };
    match obj.get("kind").and_then(Value::as_str) {
        Some("nil" | "redacted") => obj.len() == 1,
        Some("cut") => {
            obj.len() == 2
                && matches!(
                    obj.get("reason").and_then(Value::as_str),
                    Some("depth" | "size" | "cycle" | "unsupported" | "nonfinite" | "invalid")
                )
        }
        Some("roblox") => {
            if obj.len() != 3
                || !["type", "text"]
                    .iter()
                    .all(|k| obj.get(*k).and_then(Value::as_str).is_some())
            {
                return false;
            }
            obj["text"] = json!(sanitize_text(obj["text"].as_str().unwrap()));
            true
        }
        Some("table") => {
            if depth >= LIVE_MAX_RECURSION_DEPTH
                || obj
                    .keys()
                    .any(|s| !matches!(s.as_str(), "kind" | "entries" | "count" | "partial"))
            {
                return false;
            }
            let Some(partial) = obj.get("partial").and_then(Value::as_bool) else {
                return false;
            };
            let count = obj.get("count").and_then(Value::as_u64);
            if obj.contains_key("count") && count.is_none_or(|n| n > LIVE_SAFE_INTEGER) {
                return false;
            }
            let Some(entries) = obj.get_mut("entries").and_then(Value::as_array_mut) else {
                return false;
            };
            if count.is_some_and(|n| n < entries.len() as u64)
                || (!partial && count != Some(entries.len() as u64))
            {
                return false;
            }
            for entry in entries.iter_mut() {
                if entry
                    .as_object()
                    .is_none_or(|o| o.len() != 2 || !o.contains_key("value"))
                {
                    return false;
                }
                let k = entry["key"].clone();
                if !(k.is_number() || k.is_string())
                    || !validate_value(&mut entry["value"], k.as_str().unwrap_or(""), depth + 1)
                {
                    return false;
                }
            }
            entries.sort_by(|a, b| compare_keys(&a["key"], &b["key"]));
            if entries
                .windows(2)
                .any(|p| compare_keys(&p[0]["key"], &p[1]["key"]).is_eq())
            {
                return false;
            }
            // Validate even a sensitive table before replacing its contents.
            redact(v, key);
            true
        }
        _ => false,
    }
}
pub(super) fn compare_keys(a: &Value, b: &Value) -> std::cmp::Ordering {
    match (a.as_f64(), b.as_f64()) {
        (Some(a), Some(b)) => a.partial_cmp(&b).unwrap_or(std::cmp::Ordering::Equal),
        (Some(_), _) => std::cmp::Ordering::Less,
        (_, Some(_)) => std::cmp::Ordering::Greater,
        _ => a.as_str().cmp(&b.as_str()),
    }
}
impl Batch {
    pub(crate) fn prepare(&mut self) -> bool {
        if !valid_guid(&self.run_id)
            || !valid_build(&self.build)
            || self.seq == 0
            || [
                self.seq,
                self.at_ms,
                self.dropped.normal,
                self.dropped.problems,
                self.dropped.state,
                self.dropped.logs,
            ]
            .into_iter()
            .any(|n| n > LIVE_SAFE_INTEGER)
            || !players(&self.players)
        {
            return false;
        }
        self.players.sort();
        self.records.iter_mut().all(|r| {
            if r.at_ms > self.at_ms {
                return false;
            }
            let valid_id = |n: u64| (1..=LIVE_SAFE_INTEGER).contains(&n);
            match &mut r.data {
                Data::SnapshotBegin { snapshot } | Data::SnapshotEnd { snapshot, .. } => {
                    valid_id(*snapshot)
                }
                Data::Store(s) => {
                    valid_name(&s.wire)
                        && matches!(s.store_kind.as_str(), "player" | "dict" | "global")
                        && s.row_count <= LIVE_SAFE_INTEGER
                        && s.snapshot.is_none_or(valid_id)
                }
                Data::Row(row) => {
                    let name = match &row.key {
                        Key::String { value } => value.as_str(),
                        Key::Team { id, name } if valid_id(*id) && valid_name(name) => "",
                        Key::Player { player: p } if player(p) => "",
                        Key::Number { .. } | Key::Global => "",
                        _ => return false,
                    };
                    let export = row.wire.rsplit(':').next().unwrap_or("");
                    let name = if sensitive(export) { export } else { name };
                    valid_name(&row.wire)
                        && row.snapshot.is_none_or(valid_id)
                        && ((row.grants.is_some() ^ row.exclusions.is_some())
                            || (row.op == "invalid"
                                && row.grants.is_none()
                                && row.exclusions.is_none()))
                        && row.grants.iter().chain(&row.exclusions).all(|p| players(p))
                        && match row.op.as_str() {
                            "put" => row
                                .value
                                .as_mut()
                                .is_some_and(|v| validate_value(v, name, 0)),
                            "remove" | "invalid" => row.value.is_none(),
                            _ => false,
                        }
                }
                Data::Log(l) => {
                    if l.source.as_deref().is_some_and(|s| !valid_name(s))
                        || l.line.is_some_and(|n| !valid_id(n as u64))
                        || l.source.is_some() != l.line.is_some()
                    {
                        return false;
                    }
                    l.message = sanitize_text(&l.message);
                    matches!(l.level.as_str(), "output" | "warning" | "error" | "info")
                        && stack(&l.stack)
                        && ((l.side == "client" && l.player.as_ref().is_some_and(player))
                            || (l.side == "server" && l.player.is_none()))
                }
                Data::Remote(m) => {
                    if let Some(reason) = &mut m.reason {
                        *reason = sanitize_text(reason);
                    }
                    valid_name(&m.wire)
                        && valid_id(m.count)
                        && stack(&m.stack)
                        && matches!(m.call.as_str(), "event" | "request")
                        && matches!(m.validation.as_str(), "passed" | "failed" | "skipped")
                        && matches!(m.checks.as_str(), "none" | "passed" | "failed" | "skipped")
                        && matches!(
                            m.outcome.as_str(),
                            "ok" | "blocked"
                                | "rejected"
                                | "send_error"
                                | "handler_error"
                                | "check_error"
                        )
                        && (m.outcome == "ok" || m.count == 1)
                        && m.handler_us.is_none_or(|n| n <= LIVE_SAFE_INTEGER)
                        && (matches!(m.outcome.as_str(), "blocked" | "check_error")
                            == m.check_index.is_some_and(valid_id))
                        && match m.direction.as_str() {
                            "client_to_server" => {
                                m.actor.as_ref().is_some_and(player) && m.target.is_none()
                            }
                            "server_to_client" => {
                                m.actor.is_none()
                                    && m.target.as_ref().is_some_and(|t| {
                                        matches!(t.mode.as_str(), "fire" | "fireAll" | "fireExcept")
                                            && t.count <= LIVE_SAFE_INTEGER
                                            && t.count >= t.players.len() as u64
                                            && players(&t.players)
                                    })
                            }
                            _ => false,
                        }
                        && m.args.iter_mut().all(|a| {
                            valid_name(&a.name) && validate_value(&mut a.value, &a.name, 0)
                        })
                        && m.returns
                            .as_mut()
                            .is_none_or(|list| list.iter_mut().all(|v| validate_value(v, "", 0)))
                }
            }
        })
    }
}
