use super::*;
use serde::de::DeserializeOwned;

#[derive(Default, Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct SchemaQuery {
    pub place: Option<String>,
    #[serde(rename = "match")]
    pub search: Option<String>,
}

#[derive(Default, Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct ActivityQuery {
    pub show: Option<String>,
    pub event_id: Option<u64>,
    pub after_id: Option<u64>,
    #[serde(rename = "match")]
    pub search: Option<String>,
    pub place: Option<String>,
    pub limit: Option<usize>,
}
#[derive(Default, Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct StateQuery {
    pub path: Option<String>,
    pub place: Option<String>,
    pub limit: Option<usize>,
}

pub trait Query: DeserializeOwned + Serialize {
    fn validate(&self) -> Result<(), String>;
    fn parse(mut args: Value) -> Result<Self, String> {
        let fields = args.as_object_mut().ok_or("Expected an object.")?;
        for (key, value) in fields {
            if value.is_null() {
                return Err("Omit optional arguments instead of passing null.".into());
            }
            if matches!(key.as_str(), "event_id" | "after_id" | "limit")
                && let Some(n) = value.as_f64()
                && n.fract() == 0.0
                && (0.0..=LIVE_SAFE_INTEGER as f64).contains(&n)
            {
                *value = json!(n as u64);
            }
        }
        let query: Self =
            serde_json::from_value(args).map_err(|_| "Check tool argument names and types.")?;
        query.validate()?;
        Ok(query)
    }
}
fn check(name: &str, value: &Option<String>) -> Result<(), String> {
    if value
        .as_ref()
        .is_some_and(|s| s.trim().is_empty() || s.chars().any(char::is_control))
    {
        return Err(format!("Use a nonblank {name} without controls."));
    }
    Ok(())
}
fn common(place: &Option<String>, limit: Option<usize>) -> Result<(), String> {
    check("place", place)?;
    if limit == Some(0) {
        return Err("Use a positive limit.".into());
    }
    Ok(())
}
impl Query for SchemaQuery {
    fn validate(&self) -> Result<(), String> {
        common(&self.place, None)?;
        check("match", &self.search)
    }
}
impl Query for ActivityQuery {
    fn validate(&self) -> Result<(), String> {
        common(&self.place, self.limit)?;
        check("match", &self.search)?;
        if self.event_id.is_some()
            && (self.after_id.is_some()
                || self.show.is_some()
                || self.limit.is_some()
                || self.search.is_some())
        {
            return Err(
                "Use event_id alone or with place. Remove show, after_id, match and limit.".into(),
            );
        }
        if self
            .show
            .as_ref()
            .is_some_and(|s| !MCP_SHOW_VALUES.contains(&s.as_str()))
        {
            return Err(format!("Use show with {}.", MCP_SHOW_VALUES.join(", ")));
        }
        if self.event_id == Some(0)
            || self
                .event_id
                .or(self.after_id)
                .is_some_and(|i| i > LIVE_SAFE_INTEGER)
        {
            return Err("Use a valid numeric event ID without #.".into());
        }
        Ok(())
    }
}
impl Query for StateQuery {
    fn validate(&self) -> Result<(), String> {
        common(&self.place, self.limit)?;
        check("path", &self.path)?;
        if let Some(path) = &self.path {
            if path.starts_with('.') || path.contains(['\n', '\r']) {
                return Err("Invalid state path.".into());
            }
            let end = path.find('[').unwrap_or(path.len());
            if end == 0 || path[..end].ends_with('.') || path[..end].contains("..") {
                return Err("Invalid state path.".into());
            }
            selectors(&path[end..])?;
        }
        Ok(())
    }
}
pub fn validate_declared_place<'a>(
    place: Option<&str>,
    places: impl Iterator<Item = &'a String>,
) -> Result<(), String> {
    let Some(place) = place else { return Ok(()) };
    let names = places.cloned().collect::<Vec<_>>();
    if names.is_empty() {
        return Err("This project is single-place. Omit place.".into());
    }
    if !names.iter().any(|name| name == place) {
        return Err(format!(
            "Unknown place {}. Declared places are {}.",
            json!(place),
            names.join(" and ")
        ));
    }
    Ok(())
}

pub struct ShortNameTable(BTreeMap<String, String>);
impl ShortNameTable {
    pub fn new<'a>(wires: impl Iterator<Item = &'a str>) -> Self {
        let mut names = BTreeMap::new();
        let mut counts = BTreeMap::new();
        for wire in wires {
            let name = wire
                .rsplit('/')
                .next()
                .unwrap_or(wire)
                .replacen(':', ".", 1);
            if names.insert(wire.to_string(), name.clone()).is_none() {
                *counts.entry(name).or_insert(0) += 1;
            }
        }
        names.retain(|_, name| counts[name] == 1);
        Self(names)
    }
    pub fn get<'a>(&'a self, wire: &'a str) -> &'a str {
        self.0.get(wire).map_or(wire, String::as_str)
    }
}
pub fn selector(key: &Value) -> String {
    match key.as_str() {
        Some(s) if crate::compiler::luau::is_identifier(s) => format!(".{s}"),
        _ => format!("[{key}]"),
    }
}
pub(super) fn selectors(mut rest: &str) -> Result<Vec<Value>, String> {
    let mut keys = vec![];
    let invalid = "Invalid state path. Copy a path from rogrid_state.";
    while !rest.is_empty() {
        if let Some(s) = rest.strip_prefix('.') {
            let end = s.find(['.', '[']).unwrap_or(s.len());
            if !crate::compiler::luau::is_identifier(&s[..end]) {
                return Err(invalid.into());
            }
            keys.push(json!(&s[..end]));
            rest = &s[end..];
        } else if let Some(s) = rest.strip_prefix('[') {
            if let Some(t) = s.strip_prefix("team=") {
                let (id, tail) = t.split_once(']').ok_or(invalid)?;
                let id = id.parse::<u64>().map_err(|_| invalid)?;
                keys.push(json!({"team":id}));
                rest = tail;
            } else {
                let mut stream = serde_json::Deserializer::from_str(s).into_iter::<Value>();
                let key = stream.next().ok_or(invalid)?.map_err(|_| invalid)?;
                if !(key.is_string() || key.is_number())
                    || key
                        .as_str()
                        .is_some_and(|s| s.chars().any(char::is_control))
                {
                    return Err(invalid.into());
                }
                rest = s[stream.byte_offset()..].strip_prefix(']').ok_or(invalid)?;
                keys.push(key);
            }
        } else {
            return Err(invalid.into());
        }
    }
    Ok(keys)
}
