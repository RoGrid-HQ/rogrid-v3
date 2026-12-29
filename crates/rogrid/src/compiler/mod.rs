pub mod analysis;
pub mod diagnostics;
pub mod feature;
pub mod features;
pub mod ir;
pub mod layout;
pub mod luau;
pub mod resolve;
pub mod roblox_api;
pub mod schema;
pub mod stages;
pub mod types;

use std::fmt;
use std::io;
use std::path::PathBuf;

use diagnostics::Diagnostics;
use feature::Feature;
pub use ir::EmitMode;
use ir::{EmitPlan, ModuleIr, ProjectIr};
pub use schema::ProjectSchema;
use stages::emit::EmitSummary;

use crate::config::{self, ConfigError};

#[derive(Debug, Clone, Default)]
pub struct CompileOptions {
    pub root_dir: PathBuf,
    pub out_dir: Option<PathBuf>,
    pub emit_mode: EmitMode,
}

pub struct CompileOutput {
    pub dev: Option<DevMetadata>,
    pub project: ProjectIr,
    pub emit_plan: EmitPlan,
    pub diagnostics: Diagnostics,
    pub emit_summary: Option<EmitSummary>,
    pub schema: ProjectSchema,
}

#[derive(Debug)]
pub enum CompileError {
    Config(ConfigError),
    Io(io::Error),
}

impl fmt::Display for CompileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Config(err) => write!(f, "{err}"),
            Self::Io(err) => write!(f, "{err}"),
        }
    }
}

impl std::error::Error for CompileError {}

impl From<ConfigError> for CompileError {
    fn from(err: ConfigError) -> Self {
        Self::Config(err)
    }
}

impl From<io::Error> for CompileError {
    fn from(err: io::Error) -> Self {
        Self::Io(err)
    }
}

/// Runs the full compiler pipeline using all registered features and the core link stage.
pub fn compile(options: &CompileOptions) -> Result<CompileOutput, CompileError> {
    let features = features::registered_features();
    compile_internal(options, &features, true)
}

/// Runs the compiler pipeline with an explicit list of features (without the built-in
/// packaging link stage, for isolated feature tests).
pub fn compile_with_features(
    options: &CompileOptions,
    features: &[Box<dyn Feature>],
) -> Result<CompileOutput, CompileError> {
    compile_internal(options, features, false)
}

fn compile_internal(
    options: &CompileOptions,
    features: &[Box<dyn Feature>],
    run_link_stage: bool,
) -> Result<CompileOutput, CompileError> {
    let config = config::load(&options.root_dir)?;
    let mut diagnostics = Diagnostics::new();

    // Stage 1: Discover & Parse
    let discovered = stages::discover::discover(&options.root_dir, &config, &mut diagnostics)?;
    let parsed_files = stages::parse::parse_files(discovered.sources, &mut diagnostics);

    // Stage 2: Extract (raw Luau ASTs are dropped right after this stage)
    let mut project = ProjectIr::new(
        options.root_dir.clone(),
        config,
        options.emit_mode,
        discovered.scope_roots,
    );
    if project.emit_mode == EmitMode::Dev {
        project.dev_build = Some(build_stamp(&project.root_dir, &parsed_files)?);
    }
    for feature in features {
        feature.init(&mut project);
    }

    for parsed in &parsed_files {
        project.modules.push(ModuleIr {
            scope: parsed.source.scope.clone(),
            realm: parsed.source.realm,
            kind: parsed.source.kind,
            relative_path: parsed.source.relative_path.clone(),
            module_path: parsed.source.module_path.clone(),
            source: parsed.source.contents.clone(),
        });

        if !parsed.analysis.type_aliases.is_empty() {
            let aliases = project
                .type_registry
                .type_aliases
                .entry(parsed.source.relative_path.clone())
                .or_default();
            for alias in &parsed.analysis.type_aliases {
                aliases.insert(
                    alias.name.clone(),
                    types::TypeAliasIr {
                        exported: alias.exported,
                        has_generics: alias.has_generics,
                        ty: types::lower_ast_type(&alias.ty, &alias.scope_requires),
                    },
                );
            }
        }

        for feature in features {
            feature.extract(parsed, &mut project, &mut diagnostics);
        }
    }
    drop(parsed_files);

    project.module_index = resolve::ModuleIndex::build(&project.modules);

    // Stage 3: Validate
    for feature in features {
        feature.validate(&mut project, &mut diagnostics);
    }

    // Collect read-only feature schema metadata for tooling/MCP.
    let mut schema = ProjectSchema::default();
    for feature in features {
        feature.collect_schema(&project, &mut schema);
    }

    // Stage 4: Generate (only if no errors so far)
    let mut emit_plan = EmitPlan::new();
    if !diagnostics.has_errors() {
        for feature in features {
            feature.generate(&project, &mut emit_plan, &mut diagnostics);
        }
        if run_link_stage {
            if !diagnostics.has_errors() {
                stages::link::link(&project, &mut emit_plan, &mut diagnostics);
            }
        } else {
            emit_plan.finalize_boot_scripts();
        }
    }

    // Stage 5: Emit (only if no errors and an output directory was requested)
    let emit_summary = if !diagnostics.has_errors() {
        if let Some(out_dir) = &options.out_dir {
            Some(stages::emit::emit(
                &emit_plan,
                out_dir,
                &project.config.out_dir_path(),
            )?)
        } else {
            None
        }
    } else {
        None
    };

    let dev = project
        .dev_build
        .clone()
        .filter(|_| run_link_stage && !diagnostics.has_errors())
        .map(|build| DevMetadata {
            build,
            sources: std::mem::take(&mut emit_plan.sources),
        });
    Ok(CompileOutput {
        dev,
        project,
        emit_plan,
        diagnostics,
        emit_summary,
        schema,
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceEntry {
    pub segments: Vec<String>,
    pub file: String,
    pub lines: usize,
}
pub type SourceIndex = std::collections::BTreeMap<Option<String>, Vec<SourceEntry>>;
#[derive(Clone, Debug)]
pub struct DevMetadata {
    pub build: String,
    pub sources: SourceIndex,
}

fn build_stamp(root: &std::path::Path, files: &[ir::ParsedFile]) -> io::Result<String> {
    use crate::constants::*;
    use std::{collections::BTreeMap, fs, path::Path};
    fn collect(root: &Path, path: &Path, inputs: &mut BTreeMap<String, String>) -> io::Result<()> {
        let full = root.join(path);
        let meta = match full.symlink_metadata() {
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
            other => other?,
        };
        // Package mounts may themselves be symlinks. Do not recurse into
        // directory links beneath a mount.
        if meta.is_dir() || (meta.is_symlink() && path.components().count() == 1 && full.is_dir()) {
            for entry in fs::read_dir(full)? {
                collect(root, &path.join(entry?.file_name()), inputs)?;
            }
        } else if meta.is_file() || (meta.is_symlink() && full.is_file()) {
            inputs.insert(
                layout::display_forward_slashes(path),
                crate::hash::sha256_hex(&fs::read(full)?),
            );
        }
        Ok(())
    }
    let mut inputs = BTreeMap::new();
    for file in files {
        inputs.insert(
            layout::display_forward_slashes(&file.source.relative_path),
            crate::hash::sha256_hex(file.source.contents.as_bytes()),
        );
    }
    for path in [CONFIG_FILE_NAME]
        .iter()
        .chain(PACKAGE_CONFIG_FILES)
        .chain(PACKAGE_LOCK_FILES)
        .chain(PACKAGE_ROOT_DIRS)
    {
        collect(root, Path::new(path), &mut inputs)?;
    }
    let mut bytes = env!("CARGO_PKG_VERSION").as_bytes().to_vec();
    for (name, digest) in inputs {
        bytes.extend_from_slice(&(name.len() as u64).to_le_bytes());
        bytes.extend_from_slice(name.as_bytes());
        bytes.extend_from_slice(digest.as_bytes());
    }
    Ok(crate::hash::sha256_hex(&bytes)[..LIVE_BUILD_BYTES * 2].to_owned())
}
