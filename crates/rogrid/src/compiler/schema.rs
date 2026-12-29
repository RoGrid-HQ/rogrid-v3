use serde::{Deserialize, Serialize};

use crate::compiler::ir::Scope;
use crate::config::ProjectConfig;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParamSchema {
    pub name: String,
    pub ty: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EndpointSchema {
    pub specifier: String,
    pub name: String,
    pub direction: String,
    pub kind: String,
    pub unreliable: bool,
    pub await_void: bool,
    pub has_check: bool,
    pub params: Vec<ParamSchema>,
    pub return_types: Vec<String>,
    pub scope: String,
    pub places: Vec<String>,
    pub source_file: String,
    pub line: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StateSchema {
    pub specifier: String,
    pub name: String,
    pub kind: String,
    pub visibility: String,
    pub nullable: bool,
    pub value_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dict_key_type: Option<String>,
    pub scope: String,
    pub places: Vec<String>,
    pub source_file: String,
    pub line: u32,
}

/// Feature-agnostic read-only schema snapshot contributed by compiler features
/// via `Feature::collect_schema` for Inspector/MCP tooling.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectSchema {
    pub endpoints: Vec<EndpointSchema>,
    pub states: Vec<StateSchema>,
}

impl ProjectSchema {
    pub fn filter(&self, place: Option<&str>, search: Option<&str>) -> Self {
        let mut schema = self.filtered_for_place(place);
        if let Some(search) = search {
            let needle = search.to_lowercase();
            let matches = |fields: &[&str]| {
                fields
                    .iter()
                    .any(|field| field.to_lowercase().contains(&needle))
            };
            schema.endpoints.retain(|e| {
                matches(&[
                    &e.specifier,
                    &e.name,
                    &e.source_file,
                    &e.direction,
                    &e.kind,
                    &wire_id(&e.specifier, &e.name).replace(':', "."),
                    &e.return_types.join(", "),
                    if e.await_void { "await" } else { "" },
                    if e.has_check { "check" } else { "" },
                    if e.unreliable { "unreliable" } else { "" },
                ]) || e.params.iter().any(|p| matches(&[&p.name, &p.ty]))
            });
            schema.states.retain(|s| {
                matches(&[
                    &s.specifier,
                    &s.name,
                    &s.kind,
                    &s.visibility,
                    &s.value_type,
                    s.dict_key_type.as_deref().unwrap_or(""),
                    &s.source_file,
                    &wire_id(&s.specifier, &s.name).replace(':', "."),
                    if s.nullable { "nullable" } else { "" },
                ])
            });
        }
        schema
    }

    pub fn filtered_for_place(&self, place: Option<&str>) -> Self {
        let Some(place) = place else {
            return self.clone();
        };
        Self {
            endpoints: self
                .endpoints
                .iter()
                .filter(|ep| ep.places.is_empty() || ep.places.iter().any(|p| p == place))
                .cloned()
                .collect(),
            states: self
                .states
                .iter()
                .filter(|st| st.places.is_empty() || st.places.iter().any(|p| p == place))
                .cloned()
                .collect(),
        }
    }
}

/// Returns the sorted list of place names in `config` that include `scope`
/// (empty for single-place projects).
pub fn matching_places(config: &ProjectConfig, scope: &Scope) -> Vec<String> {
    if !config.is_multi_place() {
        return Vec::new();
    }
    config
        .places
        .keys()
        .filter(|place| config.includes_scope(scope, Some(place.as_str())))
        .cloned()
        .collect()
}

pub fn wire_id(specifier: &str, name: &str) -> String {
    format!("{specifier}:{name}")
}
