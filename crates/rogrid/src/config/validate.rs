use std::collections::BTreeSet;
use std::path::{Component, Path};

use crate::config::{ConfigError, ProjectConfig};
use crate::constants;

pub fn validate(config: &ProjectConfig) -> Result<(), ConfigError> {
    if config.project.name.trim().is_empty() {
        return Err(ConfigError::Validation {
            message: "`project.name` must not be empty".to_string(),
        });
    }

    if let Some(out) = &config.project.out {
        validate_relative_out_dir(out)?;
    }

    if !config.places.is_empty() && !config.project.place_ids.is_empty() {
        return Err(ConfigError::Validation {
            message: "`project.place_ids` cannot be set in multi-place projects; set `place_ids` on each `[places.<name>]` instead".to_string(),
        });
    }

    validate_place_ids("`project.place_ids`", &config.project.place_ids)?;

    if let Some(port) = config.dev.sync_port {
        if config.is_multi_place() {
            return Err(ConfigError::Validation {
                message: "`dev.sync_port` is only for single-place projects; set `sync_port` under each `[places.<name>]` instead".into(),
            });
        }
        validate_sync_port("dev", port)?;
    }
    let mut sync_ports = std::collections::BTreeMap::new();

    let mut seen_place_ids: BTreeSet<u64> = BTreeSet::new();
    let mut seen_places_ci: std::collections::BTreeMap<String, &str> =
        std::collections::BTreeMap::new();
    for place_name in config.places.keys() {
        validate_scope_name("place", place_name)?;
        let lower = place_name.to_ascii_lowercase();
        if let Some(prev) = seen_places_ci.insert(lower, place_name.as_str()) {
            return Err(ConfigError::Validation {
                message: format!(
                    "place `{place_name}` collides case-insensitively with place `{prev}` (Luau aliases and macOS/Windows filesystems are case-insensitive)"
                ),
            });
        }
    }

    let mut seen_all_groups_ci: std::collections::BTreeMap<String, String> =
        std::collections::BTreeMap::new();

    for (place_name, place_cfg) in &config.places {
        if let Some(port) = place_cfg.sync_port {
            validate_sync_port(&format!("places.{place_name}"), port)?;
            if let Some(other) = sync_ports.insert(port, place_name) {
                return Err(ConfigError::Validation {
                    message: format!(
                        "duplicate `sync_port` {port} for places `{other}` and `{place_name}`"
                    ),
                });
            }
        }
        validate_place_ids(
            &format!("`places.{place_name}.place_ids`"),
            &place_cfg.place_ids,
        )?;
        for &pid in &place_cfg.place_ids {
            if !seen_place_ids.insert(pid) {
                return Err(ConfigError::Validation {
                    message: format!(
                        "place ID `{pid}` is listed in multiple `[places.*]` entries (each Roblox place ID may belong to only one RoGrid place)"
                    ),
                });
            }
        }

        let mut seen_groups_ci = BTreeSet::new();
        for group_name in &place_cfg.groups {
            validate_scope_name("group", group_name)?;

            let lower = group_name.to_ascii_lowercase();
            if !seen_groups_ci.insert(lower.clone()) {
                return Err(ConfigError::Validation {
                    message: format!("place `{place_name}` lists duplicate group `{group_name}`"),
                });
            }

            if let Some(prev_group) = seen_all_groups_ci.get(&lower)
                && prev_group != group_name
            {
                return Err(ConfigError::Validation {
                    message: format!(
                        "group `{group_name}` collides case-insensitively with group `{prev_group}`"
                    ),
                });
            }
            seen_all_groups_ci
                .entry(lower.clone())
                .or_insert_with(|| group_name.clone());

            if let Some(colliding_place) = seen_places_ci.get(&lower) {
                return Err(ConfigError::Validation {
                    message: format!(
                        "group `{group_name}` collides with place `{colliding_place}` (place and group names share the case-insensitive `@<name>` alias namespace)"
                    ),
                });
            }
        }
    }

    Ok(())
}

fn validate_sync_port(section: &str, port: u16) -> Result<(), ConfigError> {
    if port == 0 {
        return Err(ConfigError::Validation {
            message: format!("`{section}.sync_port` must be greater than zero"),
        });
    }
    Ok(())
}

fn validate_relative_out_dir(out: &str) -> Result<(), ConfigError> {
    if out.trim().is_empty() {
        return Err(ConfigError::Validation {
            message: "`project.out` must not be empty".to_string(),
        });
    }

    let path = Path::new(out);
    if path.is_absolute() {
        return Err(ConfigError::Validation {
            message: format!("`project.out` (`{out}`) must be a relative path"),
        });
    }

    let mut first_normal: Option<&std::ffi::OsStr> = None;
    for component in path.components() {
        match component {
            Component::Normal(name) => {
                if first_normal.is_none() {
                    first_normal = Some(name);
                }
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(ConfigError::Validation {
                    message: format!(
                        "`project.out` (`{out}`) must stay inside the project directory"
                    ),
                });
            }
        }
    }

    let Some(first_name) = first_normal else {
        return Err(ConfigError::Validation {
            message: format!("`project.out` (`{out}`) must name a subdirectory"),
        });
    };

    if let Some(first_str) = first_name.to_str() {
        let is_reserved_root = first_str.eq_ignore_ascii_case(".git")
            || constants::SOURCE_ROOT_DIRS
                .iter()
                .any(|dir| first_str.eq_ignore_ascii_case(dir))
            || constants::PACKAGE_ROOT_DIRS
                .iter()
                .any(|dir| first_str.eq_ignore_ascii_case(dir));
        if is_reserved_root {
            return Err(ConfigError::Validation {
                message: format!(
                    "`project.out` (`{out}`) cannot overlap reserved source, package, or `.git` directory `{first_str}`"
                ),
            });
        }
    }

    Ok(())
}

fn validate_place_ids(field: &str, ids: &[u64]) -> Result<(), ConfigError> {
    let mut seen = BTreeSet::new();
    for &id in ids {
        if id == 0 {
            return Err(ConfigError::Validation {
                message: format!("{field} cannot contain `0` (Roblox place IDs must be positive)"),
            });
        }
        if !seen.insert(id) {
            return Err(ConfigError::Validation {
                message: format!("{field} lists duplicate place ID `{id}`"),
            });
        }
    }
    Ok(())
}

pub fn validate_scope_name(kind: &str, name: &str) -> Result<(), ConfigError> {
    if name.is_empty() {
        return Err(ConfigError::Validation {
            message: format!("{kind} name must not be empty"),
        });
    }

    if name.starts_with('_') {
        return Err(ConfigError::Validation {
            message: format!(
                "{kind} name `{name}` cannot start with `_` (reserved for RoGrid internals)"
            ),
        });
    }

    if constants::RESERVED_SCOPE_NAMES
        .iter()
        .any(|reserved| reserved.eq_ignore_ascii_case(name))
    {
        return Err(ConfigError::Validation {
            message: format!("{kind} name `{name}` is reserved"),
        });
    }

    let valid_chars = name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if !valid_chars {
        return Err(ConfigError::Validation {
            message: format!(
                "{kind} name `{name}` may only contain ASCII letters, digits, `-`, and `_`"
            ),
        });
    }

    Ok(())
}
