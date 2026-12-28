use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use crate::config::{ProjectConfig, SyncTool};
use crate::constants;

#[derive(Default)]
pub(crate) struct Options {
    pub tool: Option<SyncTool>,
    pub port: Option<u16>,
    pub places: BTreeSet<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Target {
    pub place: Option<String>,
    pub tool: SyncTool,
    pub project_file: PathBuf,
    pub port: u16,
    pub place_ids: Vec<u64>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Warning {
    pub message: String,
    pub hint: Option<String>,
}

#[derive(Default)]
pub(super) struct Plan {
    pub targets: Vec<Target>,
    pub warnings: Vec<Warning>,
}

impl Options {
    pub fn validate(&self, config: &ProjectConfig) -> Result<(), String> {
        if !config.is_multi_place() {
            if !self.places.is_empty() {
                return Err("--place requires a multi-place project".into());
            }
            return Ok(());
        }
        if let Some(name) = self
            .places
            .iter()
            .find(|name| !config.places.contains_key(*name))
        {
            return Err(format!(
                "unknown place `{name}` in --place (declared places: {})",
                config.place_order.join(", ")
            ));
        }
        if self.port.is_some() && self.places.len() != 1 {
            return Err("--sync-port requires a single --place in a multi-place project".into());
        }
        Ok(())
    }

    pub(super) fn plan(&self, root: &Path, config: &ProjectConfig, companion: Option<u16>) -> Plan {
        let mut plan = Plan::default();
        let multi = config.is_multi_place();
        // A selection that was valid at startup may no longer be valid on save.
        // Keep serving any remaining named places, but never share a port override.
        if let Err(message) = self.validate(config) {
            plan.warnings.push(Warning {
                message,
                hint: (!multi).then(|| "remove --place to sync this project".into()),
            });
            if !multi || self.port.is_some() {
                return plan;
            }
        }

        let tool = self.tool.unwrap_or(config.dev.sync);
        let first = match tool {
            SyncTool::None => {
                let flags = match (!self.places.is_empty(), self.port.is_some()) {
                    (true, true) => "--place and --sync-port",
                    (true, false) => "--place",
                    (false, true) => "--sync-port",
                    (false, false) => return plan,
                };
                plan.warnings.push(Warning {
                    message: format!("ignoring {flags} because Studio sync is disabled"),
                    hint: Some("use `--sync rojo` or `--sync argon` to enable syncing".into()),
                });
                return plan;
            }
            SyncTool::Rojo => constants::DEFAULT_ROJO_PORT,
            SyncTool::Argon => constants::DEFAULT_ARGON_PORT,
        };
        let mut reserved: BTreeSet<_> =
            config.places.values().filter_map(|p| p.sync_port).collect();
        reserved.extend(companion);
        let mut available = (first..=u16::MAX).filter(|p| !reserved.contains(p));
        let single_selection = self.places.len() == 1;
        let places = if multi {
            config
                .place_order
                .iter()
                .map(|name| Some(name.as_str()))
                .collect()
        } else {
            vec![None]
        };
        for place in places {
            let selected =
                self.places.is_empty() || place.is_some_and(|name| self.places.contains(name));
            if single_selection && !selected {
                continue;
            }

            // In a multi-place run, reserve automatic slots even for filtered or
            // unpublished places. Adding the first IDs must not move other servers.
            let configured = match place {
                None => config.dev.sync_port,
                Some(name) => config.places[name].sync_port,
            };
            let port = self.port.or(configured).or_else(|| available.next());
            if !selected {
                continue;
            }
            let ids = config.place_ids_for(place);
            if let Some(name) = place
                && !single_selection
                && ids.is_empty()
            {
                let sync = self
                    .tool
                    .map(|tool| format!(" --sync {}", tool.as_str()))
                    .unwrap_or_default();
                plan.warnings.push(Warning {
                    message: format!("skipping sync for `{name}` without place_ids"),
                    hint: Some(format!(
                        "add `place_ids = [...]` under [places.{name}] to sync multiple places safely, \
                         or run `rogrid dev{sync} --place {name}` for an unpublished local file"
                    )),
                });
                continue;
            }

            let label = place.unwrap_or(&config.project.name);
            let Some(port) = port else {
                plan.warnings.push(Warning {
                    message: format!("no available sync port for `{label}`"),
                    hint: Some("set a lower `sync_port`".into()),
                });
                continue;
            };
            if Some(port) == companion {
                plan.warnings.push(Warning {
                    message: format!(
                        "skipping sync for `{label}`: Studio Companion port {port} is already in use"
                    ),
                    hint: Some(
                        "choose another sync port or change the Companion port with --port".into(),
                    ),
                });
                continue;
            }
            plan.targets.push(Target {
                place: place.map(str::to_owned),
                tool,
                project_file: root
                    .join(config.target_dir(place))
                    .join(constants::ROJO_PROJECT_FILE_NAME),
                port,
                place_ids: ids.to_vec(),
            });
        }
        plan
    }
}
