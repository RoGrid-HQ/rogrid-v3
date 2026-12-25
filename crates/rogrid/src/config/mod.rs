mod validate;

pub use validate::validate_scope_name;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

use serde::Deserialize;

use crate::compiler::ir::Scope;
use crate::constants;

#[derive(Debug, Clone)]
pub struct PlaceTarget<'a> {
    pub place_name: Option<&'a str>,
    pub project_name: String,
    pub base_dir: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectConfig {
    pub project: ProjectSection,
    #[serde(default)]
    pub places: BTreeMap<String, PlaceConfig>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectSection {
    pub name: String,
    #[serde(default)]
    pub out: Option<String>,
    #[serde(default)]
    pub place_ids: Vec<u64>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlaceConfig {
    #[serde(default)]
    pub groups: Vec<String>,
    #[serde(default)]
    pub place_ids: Vec<u64>,
}

#[derive(Debug)]
pub enum ConfigError {
    NotFound {
        dir: PathBuf,
    },
    Io {
        path: PathBuf,
        source: io::Error,
    },
    Parse {
        path: Option<PathBuf>,
        message: String,
    },
    Validation {
        message: String,
    },
}

impl ConfigError {
    pub fn hint(&self) -> Option<&'static str> {
        match self {
            Self::NotFound { .. } => Some("run this inside a RoGrid project directory"),
            Self::Io { .. } | Self::Parse { .. } | Self::Validation { .. } => None,
        }
    }
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound { dir } => write!(
                f,
                "no `{}` found in `{}`",
                constants::CONFIG_FILE_NAME,
                dir.display()
            ),
            Self::Io { path, source } => {
                write!(f, "failed to read `{}`: {source}", path.display())
            }
            Self::Parse {
                path: Some(path),
                message,
            } => write!(f, "failed to parse `{}`: {message}", path.display()),
            Self::Parse {
                path: None,
                message,
            } => write!(
                f,
                "failed to parse {}: {message}",
                constants::CONFIG_FILE_NAME
            ),
            Self::Validation { message } => write!(f, "{message}"),
        }
    }
}

impl std::error::Error for ConfigError {}

impl ProjectConfig {
    /// Returns the configured output directory name, falling back to `DEFAULT_OUT_DIR`.
    pub fn out_dir_name(&self) -> &str {
        self.project
            .out
            .as_deref()
            .unwrap_or(constants::DEFAULT_OUT_DIR)
    }

    /// Returns the normalized relative output directory path (stripping leading `./`).
    pub fn out_dir_path(&self) -> PathBuf {
        let mut out = PathBuf::new();
        for component in Path::new(self.out_dir_name()).components() {
            if let Component::Normal(part) = component {
                out.push(part);
            }
        }
        out
    }

    pub fn is_multi_place(&self) -> bool {
        !self.places.is_empty()
    }

    /// Returns the configured Roblox place IDs for the given target (`None` = single-place).
    pub fn place_ids_for(&self, place_name: Option<&str>) -> &[u64] {
        match place_name {
            None => &self.project.place_ids,
            Some(name) => self
                .places
                .get(name)
                .map(|cfg| cfg.place_ids.as_slice())
                .unwrap_or(&[]),
        }
    }

    /// Returns all unique group names referenced by any configured place.
    pub fn referenced_groups(&self) -> BTreeSet<String> {
        self.places
            .values()
            .flat_map(|place| place.groups.iter().cloned())
            .collect()
    }

    /// Zero-allocation check for whether `name` is referenced as a group by any place.
    pub fn is_referenced_group(&self, name: &str) -> bool {
        self.places
            .values()
            .any(|place| place.groups.iter().any(|g| g == name))
    }

    /// Returns `true` if `scope` is included in the given place target (`None` = single-place).
    pub fn includes_scope(&self, scope: &Scope, place_name: Option<&str>) -> bool {
        match (scope, place_name) {
            (Scope::Root, _) => true,
            (_, None) => false,
            (Scope::Place(p), Some(target)) => p == target,
            (Scope::Group(g), Some(target)) => self
                .places
                .get(target)
                .is_some_and(|cfg| cfg.groups.iter().any(|group| group == g)),
        }
    }

    /// Returns all output targets (1 for single-place, 1 per configured place for multi-place).
    pub fn place_targets(&self) -> Vec<PlaceTarget<'_>> {
        let out_root = self.out_dir_path();
        if !self.is_multi_place() {
            return vec![PlaceTarget {
                place_name: None,
                project_name: self.project.name.clone(),
                base_dir: out_root,
            }];
        }

        self.places
            .keys()
            .map(|place_name| PlaceTarget {
                place_name: Some(place_name.as_str()),
                project_name: format!("{}-{place_name}", self.project.name),
                base_dir: out_root.join(constants::PLACES_DIR_NAME).join(place_name),
            })
            .collect()
    }
}

/// Loads and validates `rogrid.toml` from `root_dir`.
pub fn load(root_dir: &Path) -> Result<ProjectConfig, ConfigError> {
    let path = root_dir.join(constants::CONFIG_FILE_NAME);
    let raw = fs::read_to_string(&path).map_err(|source| {
        if source.kind() == io::ErrorKind::NotFound {
            ConfigError::NotFound {
                dir: root_dir.to_path_buf(),
            }
        } else {
            ConfigError::Io {
                path: path.clone(),
                source,
            }
        }
    })?;

    let config: ProjectConfig = toml::from_str(&raw).map_err(|err| ConfigError::Parse {
        path: Some(path),
        message: err.to_string(),
    })?;

    validate::validate(&config)?;
    Ok(config)
}

/// Parses and validates a `rogrid.toml` string directly.
pub fn parse_str(input: &str) -> Result<ProjectConfig, ConfigError> {
    let config: ProjectConfig = toml::from_str(input).map_err(|err| ConfigError::Parse {
        path: None,
        message: err.to_string(),
    })?;

    validate::validate(&config)?;
    Ok(config)
}
