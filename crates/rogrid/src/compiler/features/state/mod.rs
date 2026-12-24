mod codegen;
mod extract;
mod ir;
mod stubs;
mod validate;

use crate::compiler::diagnostics::Diagnostics;
use crate::compiler::feature::Feature;
use crate::compiler::ir::{EmitPlan, ParsedFile, ProjectIr};
use crate::compiler::layout::display_forward_slashes;
use crate::compiler::schema::{ProjectSchema, StateSchema, matching_places};
use ir::{StateIr, StateKind, StateVisibility};

/// Compiles module-scoped `@rogrid/state` declarations (`State.global`, `State.player`,
/// `State.dict`), visibility controls (`State.show`, `State.hide`), and client `State.watch`:
/// validates exported state handles, options, and value/key types, and emits the `--!strict`
/// runtime, `@state/...` client proxies, server/client boot scripts, and editor stubs.
pub struct StateFeature;

impl Feature for StateFeature {
    fn name(&self) -> &'static str {
        "state"
    }

    fn init(&self, project: &mut ProjectIr) {
        extract::init(project);
    }

    fn extract(&self, file: &ParsedFile, project: &mut ProjectIr, diagnostics: &mut Diagnostics) {
        extract::extract(file, project, diagnostics);
    }

    fn validate(&self, project: &mut ProjectIr, diagnostics: &mut Diagnostics) {
        validate::validate(project, diagnostics);
    }

    fn generate(
        &self,
        project: &ProjectIr,
        emit_plan: &mut EmitPlan,
        diagnostics: &mut Diagnostics,
    ) {
        codegen::generate(project, emit_plan, diagnostics);
    }

    fn collect_schema(&self, project: &ProjectIr, schema: &mut ProjectSchema) {
        let Some(state_ir) = project.features.get::<StateIr>() else {
            return;
        };

        for module in &project.modules {
            let Some(state_mod) = state_ir.modules.get(&module.relative_path) else {
                continue;
            };

            for decl in &state_mod.decls {
                let places = matching_places(&project.config, &decl.scope);
                let (value_type, dict_key_type) = match &decl.resolved {
                    Some(resolved) => (
                        resolved.value_type.to_luau_type(),
                        resolved.dict_key.as_ref().map(|k| k.to_luau_type()),
                    ),
                    None => ("unknown".to_string(), None),
                };

                schema.states.push(StateSchema {
                    specifier: state_mod.state_specifier.clone(),
                    name: decl.name.clone(),
                    kind: match decl.kind {
                        StateKind::Global => "global".to_string(),
                        StateKind::Player => "player".to_string(),
                        StateKind::Dict => "dict".to_string(),
                    },
                    visibility: match decl.visibility {
                        StateVisibility::Public => "public".to_string(),
                        StateVisibility::Private => "private".to_string(),
                    },
                    nullable: decl.nullable,
                    value_type,
                    dict_key_type,
                    scope: decl.scope.to_string(),
                    places,
                    source_file: display_forward_slashes(&decl.source_module),
                    line: decl.span.begin.line + 1,
                });
            }
        }
    }
}
