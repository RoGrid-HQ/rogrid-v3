mod validate;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::constants;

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
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlaceConfig {
    #[serde(default)]
    pub groups: Vec<String>,
}

#[derive(Debug)]
pub enum ConfigError {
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

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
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

    pub fn is_multi_place(&self) -> bool {
        !self.places.is_empty()
    }

    /// Returns all unique group names referenced by any configured place.
    pub fn referenced_groups(&self) -> BTreeSet<String> {
        self.places
            .values()
            .flat_map(|place| place.groups.iter().cloned())
            .collect()
    }
}

/// Loads and validates `rogrid.toml` from `root_dir`.
pub fn load(root_dir: &Path) -> Result<ProjectConfig, ConfigError> {
    let path = root_dir.join(constants::CONFIG_FILE_NAME);
    let raw = fs::read_to_string(&path).map_err(|source| ConfigError::Io {
        path: path.clone(),
        source,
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
