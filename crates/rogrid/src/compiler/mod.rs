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

        if !parsed.ast.require_bindings.is_empty() {
            let bindings = project
                .type_registry
                .require_bindings
                .entry(parsed.source.relative_path.clone())
                .or_default();
            for rb in &parsed.ast.require_bindings {
                bindings.insert(rb.binding.clone(), rb.target.clone());
            }
        }

        if !parsed.ast.type_aliases.is_empty() {
            let aliases = project
                .type_registry
                .type_aliases
                .entry(parsed.source.relative_path.clone())
                .or_default();
            for alias in &parsed.ast.type_aliases {
                aliases.insert(
                    alias.name.clone(),
                    types::TypeAliasIr {
                        exported: alias.exported,
                        has_generics: alias.has_generics,
                        ty: types::lower_ast_type(&alias.ty),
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

    Ok(CompileOutput {
        project,
        emit_plan,
        diagnostics,
        emit_summary,
        schema,
    })
}
